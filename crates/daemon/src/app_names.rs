//! 应用显示名：手动别名 → 桌面快捷方式 → 进程名兜底。
//!
//! 守护进程只有可执行文件路径。这里用可执行文件名去匹配 `.desktop` 文件的
//! `TryExec`/`Exec`，取其按系统语言本地化的 `Name`；扫描结果按目录修改时间缓存。

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

use crate::history::AppDayRow;

/// 只负责启动其他程序的命令，不能用来识别应用。
const LAUNCHERS: &[&str] = &[
    "flatpak", "env", "sh", "bash", "dash", "python", "python3", "nohup", "sudo", "run.sh",
];

/// 解析 `.desktop` 文件，返回 `(可执行文件名, 显示名)`。
///
/// 显示名依次取 `Name[lang_COUNTRY]`、`Name[lang]`、`Name`；`lang` 形如 `zh_CN.UTF-8`。
pub fn parse_desktop_entry(text: &str, locale: &str) -> Option<(String, String)> {
    let mut candidates = locale_candidates(locale);
    candidates.push(String::new());
    let mut name = None;
    for candidate in candidates {
        let prefix = if candidate.is_empty() {
            "Name=".to_owned()
        } else {
            format!("Name[{candidate}]=")
        };
        if let Some(value) = text
            .lines()
            .find_map(|line| line.strip_prefix(&*prefix))
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            name = Some(value.to_owned());
            break;
        }
    }
    let exec = ["TryExec=", "Exec="].iter().find_map(|prefix| {
        text.lines()
            .find_map(|line| line.strip_prefix(*prefix))
            .and_then(exec_base)
    })?;
    Some((exec, name?))
}

/// `zh_CN.UTF-8` → `["zh_CN", "zh"]`；无法识别时返回空列表。
pub fn locale_candidates(locale: &str) -> Vec<String> {
    let tag = locale.split('.').next().unwrap_or_default().trim();
    if matches!(tag, "" | "C" | "POSIX") {
        return Vec::new();
    }
    let mut parts = tag.split(['-', '_']).filter(|part| !part.is_empty());
    let Some(language) = parts.next().map(str::to_owned) else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    if let Some(country) = parts.next() {
        if country.len() == 2 {
            candidates.push(format!("{language}_{}", country.to_ascii_uppercase()));
        }
    }
    candidates.push(language);
    candidates
}

/// 取 `Exec` 的第一个词（程序名），忽略字段码；通用启动器返回 `None`。
fn exec_base(exec: &str) -> Option<String> {
    let word = exec
        .split_whitespace()
        .find(|word| !word.starts_with('%'))
        .map(|word| word.trim_matches('"'))?;
    let base = Path::new(word).file_name()?.to_str()?;
    if base.is_empty() || LAUNCHERS.contains(&base) {
        return None;
    }
    Some(base.to_owned())
}

/// XDG 应用目录：用户目录在前，其后是系统数据目录。
pub fn desktop_dirs(
    data_home: Option<OsString>,
    data_dirs: Option<OsString>,
    home: Option<OsString>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = data_home.filter(|value| !value.is_empty()) {
        dirs.push(PathBuf::from(home).join("applications"));
    } else if let Some(home) = home.filter(|value| !value.is_empty()) {
        dirs.push(
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("applications"),
        );
    }
    let system = data_dirs
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/share:/usr/share"));
    for root in system
        .to_string_lossy()
        .split(':')
        .filter(|part| !part.is_empty())
    {
        dirs.push(Path::new(root).join("applications"));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    dirs
}

fn dir_stamp(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// 扫描应用目录，建立「可执行文件名 → 显示名」索引。
pub fn scan_desktop_entries(dirs: &[PathBuf], locale: &str) -> BTreeMap<String, String> {
    let mut index = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "desktop"))
            .collect();
        files.sort();
        for file in files {
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            if let Some((exec, name)) = parse_desktop_entry(&text, locale) {
                // 用户目录在前，先到先得。
                index.entry(exec).or_insert(name);
            }
        }
    }
    index
}

struct Cache {
    stamps: Vec<Option<SystemTime>>,
    index: BTreeMap<String, String>,
}

/// 显示名解析器；别名可随配置更新，桌面快捷方式索引按目录变化自动重建。
pub struct NameResolver {
    aliases: Mutex<BTreeMap<String, String>>,
    dirs: Vec<PathBuf>,
    locale: String,
    cache: Mutex<Option<Cache>>,
}

impl NameResolver {
    pub fn new(aliases: BTreeMap<String, String>, dirs: Vec<PathBuf>, locale: String) -> Self {
        Self {
            aliases: Mutex::new(aliases),
            dirs,
            locale,
            cache: Mutex::new(None),
        }
    }

    /// 读取系统语言，建立默认解析器。
    pub fn from_env(aliases: BTreeMap<String, String>) -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| value != "C"))
            .unwrap_or_default();
        Self::new(
            aliases,
            desktop_dirs(
                std::env::var_os("XDG_DATA_HOME"),
                std::env::var_os("XDG_DATA_DIRS"),
                std::env::var_os("HOME"),
            ),
            locale,
        )
    }

    pub fn set_aliases(&self, aliases: BTreeMap<String, String>) {
        if let Ok(mut current) = self.aliases.lock() {
            *current = aliases;
        }
    }

    fn index<'a>(&self, cache: &'a mut Option<Cache>) -> &'a BTreeMap<String, String> {
        let stamps: Vec<Option<SystemTime>> = self.dirs.iter().map(|dir| dir_stamp(dir)).collect();
        if cache.as_ref().is_none_or(|entry| entry.stamps != stamps) {
            *cache = Some(Cache {
                stamps,
                index: scan_desktop_entries(&self.dirs, &self.locale),
            });
        }
        &cache.as_ref().expect("cache is initialized above").index
    }

    /// 解析一个应用的显示名：别名 → 桌面快捷方式 → 兜底名称。
    pub fn display_name(&self, app: &str, fallback: &str) -> String {
        if let Some(alias) = self
            .aliases
            .lock()
            .ok()
            .and_then(|aliases| aliases.get(app).cloned())
        {
            return alias;
        }
        if let Ok(mut cache) = self.cache.lock() {
            if let Some(name) = self.index(&mut cache).get(app) {
                return name.clone();
            }
        }
        if fallback.is_empty() {
            app.to_owned()
        } else {
            fallback.to_owned()
        }
    }

    /// 就地把一排行表中的应用标识换成显示名。
    pub fn resolve(&self, rows: &mut [AppDayRow]) {
        for row in rows {
            let fallback = std::mem::take(&mut row.name);
            row.name = self.display_name(&row.app, &fallback);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WECHAT: &str = "[Desktop Entry]\nType=Application\nName=WeChat\nName[zh_CN]=微信\nName[zh_CN.UTF-8]=微信\nExec=/opt/wechat/wechat %U\nTryExec=wechat\n";

    #[test]
    fn desktop_entry_prefers_try_exec_and_the_localized_name() {
        assert_eq!(
            parse_desktop_entry(WECHAT, "zh_CN.UTF-8"),
            Some(("wechat".to_owned(), "微信".to_owned()))
        );
        assert_eq!(
            parse_desktop_entry(WECHAT, "en_US.UTF-8"),
            Some(("wechat".to_owned(), "WeChat".to_owned()))
        );
        assert_eq!(
            parse_desktop_entry("Exec=flatpak run app.x\n", "zh_CN"),
            None
        );
        assert_eq!(parse_desktop_entry("Name=x\n", "zh_CN"), None);
    }

    #[test]
    fn locale_candidates_strip_encoding_and_sort_by_specificity() {
        assert_eq!(locale_candidates("zh_CN.UTF-8"), ["zh_CN", "zh"]);
        assert_eq!(locale_candidates("en"), ["en"]);
        assert!(locale_candidates("C").is_empty());
    }

    #[test]
    fn desktop_dirs_put_the_user_directory_first() {
        let dirs = desktop_dirs(
            Some("/home/u/.data".into()),
            Some("/usr/share".into()),
            Some("/home/u".into()),
        );
        assert_eq!(
            dirs,
            [
                PathBuf::from("/home/u/.data/applications"),
                PathBuf::from("/usr/share/applications")
            ]
        );
        let dirs = desktop_dirs(None, None, Some("/home/u".into()));
        assert_eq!(dirs[0], PathBuf::from("/home/u/.local/share/applications"));
        assert!(dirs.contains(&PathBuf::from("/usr/share/applications")));
    }

    #[test]
    fn resolver_prefers_alias_then_desktop_entry_then_fallback() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("wechat.desktop"), WECHAT).unwrap();
        let aliases = BTreeMap::from([("browser".to_owned(), "我的浏览器".to_owned())]);
        let resolver = NameResolver::new(aliases, vec![dir.path().to_owned()], "zh_CN".into());

        let mut rows = vec![
            AppDayRow {
                app: "browser".into(),
                name: "firefox".into(),
                rx: 1,
                tx: 1,
            },
            AppDayRow {
                app: "wechat".into(),
                name: "wechat".into(),
                rx: 1,
                tx: 1,
            },
            AppDayRow {
                app: "unknown-tool".into(),
                name: "unknown-tool".into(),
                rx: 1,
                tx: 1,
            },
        ];
        resolver.resolve(&mut rows);
        assert_eq!(rows[0].name, "我的浏览器");
        assert_eq!(rows[1].name, "微信");
        assert_eq!(rows[2].name, "unknown-tool");
    }
}
