//! 检查 GitHub Releases 是否有新版本。
//!
//! 切片 A 只做「检查 + 前往下载」：不下载安装包、不校验、不提权、不重启。
//! 无 IO 的纯函数集中在文件前半部分并配单元测试；HTTP 与 dpkg 子进程在后半部分。

use semver::Version;
use serde::Deserialize;
use std::time::Duration;
use trafficview_core::i18n::{tr, trf, Language};

/// 从 `trafficview_1.3.0-1_amd64.deb` 解析上游版本与架构；不是本项目的 deb 时返回 `None`。
pub fn parse_asset_name(name: &str) -> Option<(Version, String)> {
    let stem = name.strip_prefix("trafficview_")?.strip_suffix(".deb")?;
    let (deb_version, arch) = stem.rsplit_once('_')?;
    Some((upstream_version(deb_version)?, arch.to_owned()))
}

/// 从 Debian 版本号（可含 epoch 与修订号）取上游版本；不是三段语义化版本时返回 `None`。
pub fn upstream_version(deb_version: &str) -> Option<Version> {
    let trimmed = deb_version.trim();
    let without_epoch = trimmed.split_once(':').map_or(trimmed, |(_, rest)| rest);
    // 最后一个 `-` 之后是 Debian 修订号，不属于上游版本。
    let upstream = without_epoch
        .rsplit_once('-')
        .map_or(without_epoch, |(version, _)| version);
    Version::parse(upstream).ok()
}

/// `releases/latest` 中本功能用到的字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: Version,
    pub published_at: String,
    pub html_url: String,
    pub notes: String,
    /// 当前架构对应的 deb 资产名；该 Release 没有对应架构的包时为 `None`。
    pub asset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    Network(String),
    RateLimited,
    HttpStatus(u16),
    Malformed(&'static str),
}

#[derive(Deserialize)]
struct ReleaseJson {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

#[derive(Deserialize)]
struct AssetJson {
    name: String,
}

/// 解析 `releases/latest` 响应体。版本号只认资产文件名，不依赖 tag 前缀。
pub fn parse_latest_release(body: &str, arch: &str) -> Result<ReleaseInfo, CheckError> {
    let release: ReleaseJson =
        serde_json::from_str(body).map_err(|_| CheckError::Malformed("json"))?;
    let assets: Vec<(Version, String, &str)> = release
        .assets
        .iter()
        .filter_map(|asset| {
            parse_asset_name(&asset.name)
                .map(|(version, asset_arch)| (version, asset_arch, asset.name.as_str()))
        })
        .collect();
    // 先找当前架构的包；找不到时取第一个包，只为拿到版本号，`asset` 保持 `None`。
    let (version, asset_arch, asset_name) = assets
        .iter()
        .find(|(_, asset_arch, _)| asset_arch == arch)
        .or_else(|| assets.first())
        .ok_or(CheckError::Malformed("no deb asset"))?;
    Ok(ReleaseInfo {
        tag: release.tag_name,
        version: version.clone(),
        published_at: release.published_at,
        html_url: release.html_url,
        notes: release.body.replace("\r\n", "\n"),
        asset: (asset_arch == arch).then(|| (*asset_name).to_owned()),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    UpToDate { version: Version },
    Available { release: ReleaseInfo, arch: String },
    Failed(CheckError),
}

/// 与本地版本比较：只有严格更新才提示；本地更新（如自编译的开发版）视为已是最新。
pub fn evaluate(release: ReleaseInfo, local: &Version, arch: &str) -> UpdateOutcome {
    if release.version > *local {
        UpdateOutcome::Available {
            release,
            arch: arch.to_owned(),
        }
    } else {
        UpdateOutcome::UpToDate {
            version: local.clone(),
        }
    }
}

/// GitHub 的 `published_at` 是 RFC 3339；统一展示 UTC 日历日，避免受本机时区影响。
pub fn publish_date(published_at: &str) -> &str {
    match published_at.as_bytes().get(10) {
        Some(b'T' | b't' | b' ') => &published_at[..10],
        _ => published_at,
    }
}

pub const DEFAULT_API_BASE: &str = "https://api.github.com/repos/umgsai/TrafficView";
/// 仅供测试指向本地假服务器；为空时使用 `DEFAULT_API_BASE`。
pub const ENV_API_BASE: &str = "TRAFFICVIEW_UPDATE_API_URL";
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY_BYTES: u64 = 1_048_576;

/// 拼出 `releases/latest` 的完整地址。
pub fn api_base_url_from(override_value: Option<&str>) -> String {
    let base = override_value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_API_BASE);
    format!("{}/releases/latest", base.trim_end_matches('/'))
}

/// 检查流程的可注入核心；`base` 形如 `https://api.github.com/repos/umgsai/TrafficView`。
/// 跟随系统代理环境变量（`http_proxy`/`https_proxy`/`no_proxy`）。
pub fn check_with(base: &str, arch: &str, local: &Version) -> UpdateOutcome {
    check(base, arch, local, true)
}

/// 仅供测试：直连而不经过系统代理，让本地假服务器不依赖开发机的代理配置。
#[cfg(test)]
fn check_direct(base: &str, arch: &str, local: &Version) -> UpdateOutcome {
    check(base, arch, local, false)
}

fn check(base: &str, arch: &str, local: &Version, env_proxy: bool) -> UpdateOutcome {
    match fetch_latest(&api_base_url_from(Some(base)), arch, env_proxy) {
        Ok(release) => evaluate(release, local, arch),
        Err(error) => UpdateOutcome::Failed(error),
    }
}

/// 用户点击「检查更新」时在独立线程调用：读取本机架构与已安装版本，再联网检查。
/// API 地址可被 `ENV_API_BASE` 覆盖（仅供测试），空白或未设置时用 `DEFAULT_API_BASE`。
pub fn check_now() -> UpdateOutcome {
    let arch = architecture().unwrap_or_else(|| "unknown".to_owned());
    let local = installed_version().unwrap_or_else(|| {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version::new(0, 0, 0))
    });
    let base = std::env::var(ENV_API_BASE).unwrap_or_else(|_| DEFAULT_API_BASE.to_owned());
    check_with(&base, &arch, &local)
}

fn fetch_latest(url: &str, arch: &str, env_proxy: bool) -> Result<ReleaseInfo, CheckError> {
    let mut builder = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // 4xx/5xx 不转成 Err，才能读到限流响应头并区分 403 的两种含义。
        .http_status_as_error(false);
    if !env_proxy {
        builder = builder.proxy(None);
    }
    let agent: ureq::Agent = builder.build().into();
    let mut response = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header(
            "User-Agent",
            concat!("trafficview-settings/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|error| CheckError::Network(error.to_string()))?;
    let status = response.status().as_u16();
    let rate_limited = status == 403
        && response
            .headers()
            .get("X-RateLimit-Remaining")
            .is_some_and(|value| value == "0");
    if rate_limited {
        return Err(CheckError::RateLimited);
    }
    if !(200..300).contains(&status) {
        return Err(CheckError::HttpStatus(status));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .map_err(|_| CheckError::Malformed("body"))?;
    parse_latest_release(&body, arch)
}

/// 「没有适用于当前架构的安装包」附注；不适用时返回空串。
pub fn asset_note(outcome: &UpdateOutcome, lang: Language) -> String {
    match outcome {
        UpdateOutcome::Available { release, arch } if release.asset.is_none() => {
            trf(lang, "settings.update.no_package", &[("arch", arch)])
        }
        _ => String::new(),
    }
}

/// 状态行文案；界面层只负责把返回值放进标签。
pub fn describe(outcome: &UpdateOutcome, lang: Language) -> String {
    match outcome {
        UpdateOutcome::UpToDate { version } => trf(
            lang,
            "settings.update.up_to_date",
            &[("version", &version.to_string())],
        ),
        UpdateOutcome::Available { release, .. } => trf(
            lang,
            "settings.update.available",
            &[
                ("version", &release.version.to_string()),
                ("date", publish_date(&release.published_at)),
            ],
        ),
        UpdateOutcome::Failed(CheckError::Network(_)) => {
            tr(lang, "settings.update.error_network").to_owned()
        }
        UpdateOutcome::Failed(CheckError::RateLimited) => {
            tr(lang, "settings.update.error_rate_limited").to_owned()
        }
        UpdateOutcome::Failed(CheckError::HttpStatus(code)) => trf(
            lang,
            "settings.update.error_status",
            &[("code", &code.to_string())],
        ),
        UpdateOutcome::Failed(CheckError::Malformed(_)) => {
            tr(lang, "settings.update.error_malformed").to_owned()
        }
    }
}

const PACKAGE: &str = "trafficview";

/// 解析 `dpkg-query --show --showformat='${Status}\t${Version}'` 的输出。
pub fn installed_version_from_query(output: &str) -> Option<Version> {
    let (status, version) = output.trim().split_once('\t')?;
    (status == "install ok installed")
        .then(|| upstream_version(version))
        .flatten()
}

/// 运行 dpkg 系工具并返回去掉首尾空白的 stdout；命令不存在或退出码非 0 时为 `None`。
fn dpkg_output(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `dpkg --print-architecture`；非 deb 系或 dpkg 不可用时为 `None`。
pub fn architecture() -> Option<String> {
    dpkg_output("dpkg", &["--print-architecture"])
}

/// 已安装的 trafficview 包版本；未通过 deb 安装时为 `None`，由调用方回退到编译期版本。
pub fn installed_version() -> Option<Version> {
    installed_version_from_query(&dpkg_output(
        "dpkg-query",
        &["--show", "--showformat=${Status}\t${Version}", PACKAGE],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use semver::Version;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn asset_name_yields_version_and_arch() {
        assert_eq!(
            parse_asset_name("trafficview_1.3.0-1_amd64.deb"),
            Some((v("1.3.0"), "amd64".into()))
        );
        assert_eq!(
            parse_asset_name("trafficview_1.3.0_arm64.deb"),
            Some((v("1.3.0"), "arm64".into()))
        );
    }

    #[test]
    fn asset_name_rejects_other_packages() {
        for name in [
            "trafficview_1.3.0-1_amd64.tar.gz",
            "SUMO_1.0_amd64.deb",
            "trafficview_x_amd64.deb",
            "SHA256SUMS",
            "",
        ] {
            assert_eq!(parse_asset_name(name), None, "{name}");
        }
    }

    #[test]
    fn deb_version_strips_epoch_and_revision() {
        assert_eq!(upstream_version("1.2.0-1\n"), Some(v("1.2.0")));
        assert_eq!(upstream_version("1:1.2.0-1"), Some(v("1.2.0")));
        assert_eq!(upstream_version("1.2.0"), Some(v("1.2.0")));
    }

    #[test]
    fn deb_version_revision_is_not_a_prerelease() {
        // 不能把 `1.2.0-1` 当成 semver 预发布版 1.2.0-1。
        assert_eq!(upstream_version("1.2.0-1").unwrap().pre.as_str(), "");
    }

    #[test]
    fn deb_version_rejects_non_semver() {
        assert_eq!(upstream_version("1.2.0~rc1-1"), None);
        assert_eq!(upstream_version(""), None);
    }

    /// 取自真实 `v1.3.0` 响应并删去无关字段。
    /// 正文含 Markdown 标题（`"# ` 会结束 `r#"…"#`），所以用两级 `#`。
    const FIXTURE: &str = r##"{
      "tag_name": "v1.3.0",
      "name": "TrafficView 1.3.0",
      "draft": false,
      "prerelease": false,
      "html_url": "https://github.com/umgsai/TrafficView/releases/tag/v1.3.0",
      "body": "# TrafficView 1.3.0 发行说明\r\n\r\n新增流量月历。",
      "published_at": "2026-11-29T10:09:46Z",
      "assets": [
        {"name": "trafficview_1.3.0-1_amd64.deb",
         "browser_download_url": "https://github.com/umgsai/TrafficView/releases/download/v1.3.0/trafficview_1.3.0-1_amd64.deb"},
        {"name": "SHA256SUMS"}
      ]
    }"##;

    #[test]
    fn release_keeps_asset_for_current_arch() {
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        assert_eq!(release.version, v("1.3.0"));
        assert_eq!(
            release.asset.as_deref(),
            Some("trafficview_1.3.0-1_amd64.deb")
        );
        assert_eq!(
            release.html_url,
            "https://github.com/umgsai/TrafficView/releases/tag/v1.3.0"
        );
        assert_eq!(release.published_at, "2026-11-29T10:09:46Z");
    }

    #[test]
    fn release_without_matching_arch_still_reports_version() {
        let release = parse_latest_release(FIXTURE, "arm64").unwrap();
        assert_eq!(release.version, v("1.3.0"));
        assert_eq!(release.asset, None);
    }

    #[test]
    fn release_version_comes_from_asset_not_tag() {
        let body = FIXTURE
            .replace("\"v1.3.0\"", "\"1.3.0\"")
            .replace("trafficview_1.3.0-1", "trafficview_1.4.0-1");
        let release = parse_latest_release(&body, "amd64").unwrap();
        assert_eq!(release.version, v("1.4.0"));
        assert_eq!(release.tag, "1.3.0");
    }

    #[test]
    fn release_notes_normalize_line_endings() {
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        assert!(release.notes.contains("\n\n新增"));
        assert!(!release.notes.contains('\r'));
    }

    #[test]
    fn release_without_deb_asset_is_malformed() {
        let body = r#"{"tag_name":"v9.0.0","html_url":"https://example.invalid","assets":[{"name":"SHA256SUMS"}]}"#;
        assert_eq!(
            parse_latest_release(body, "amd64"),
            Err(CheckError::Malformed("no deb asset"))
        );
    }

    #[test]
    fn release_without_html_url_is_malformed() {
        assert_eq!(
            parse_latest_release("{}", "amd64"),
            Err(CheckError::Malformed("json"))
        );
        assert_eq!(
            parse_latest_release("not json", "amd64"),
            Err(CheckError::Malformed("json"))
        );
    }

    #[test]
    fn newer_release_is_available() {
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        let outcome = evaluate(release, &v("1.2.0"), "amd64");
        assert!(
            matches!(outcome, UpdateOutcome::Available { release, .. } if release.version == v("1.3.0"))
        );
    }

    #[test]
    fn same_or_older_release_is_up_to_date() {
        for local in ["1.3.0", "1.4.0"] {
            let release = parse_latest_release(FIXTURE, "amd64").unwrap();
            let outcome = evaluate(release, &v(local), "amd64");
            assert_eq!(outcome, UpdateOutcome::UpToDate { version: v(local) });
        }
    }

    #[test]
    fn numeric_not_lexicographic_comparison() {
        let body = FIXTURE.replace("trafficview_1.3.0-1", "trafficview_1.10.0-1");
        let release = parse_latest_release(&body, "amd64").unwrap();
        assert!(matches!(
            evaluate(release, &v("1.9.0"), "amd64"),
            UpdateOutcome::Available { .. }
        ));
    }

    #[test]
    fn publish_date_is_utc_calendar_day() {
        assert_eq!(publish_date("2026-11-29T23:30:00Z"), "2026-11-29");
        assert_eq!(publish_date("2026-11-29T10:09:46+08:00"), "2026-11-29");
        assert_eq!(publish_date("bad"), "bad");
        assert_eq!(publish_date(""), "");
    }

    #[test]
    fn installed_version_requires_installed_status() {
        assert_eq!(
            installed_version_from_query("install ok installed\t1.2.0-1\n"),
            Some(v("1.2.0"))
        );
        // 已卸载仅剩配置（rc）的包不算已安装。
        assert_eq!(
            installed_version_from_query("deinstall ok config-files\t1.2.0-1"),
            None
        );
        assert_eq!(installed_version_from_query(""), None);
    }

    #[test]
    fn status_texts_cover_every_outcome_in_both_languages() {
        use trafficview_core::i18n::Language;
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        let cases = [
            (
                UpdateOutcome::UpToDate {
                    version: v("1.3.0"),
                },
                Language::Zh,
                "已是最新版本 1.3.0。",
            ),
            (
                UpdateOutcome::UpToDate {
                    version: v("1.3.0"),
                },
                Language::En,
                "You are on the latest version 1.3.0.",
            ),
            (
                evaluate(release.clone(), &v("1.2.0"), "amd64"),
                Language::Zh,
                "发现新版本 1.3.0，发布于 2026-11-29。",
            ),
            (
                UpdateOutcome::Failed(CheckError::RateLimited),
                Language::En,
                "Too many requests. Please try again later.",
            ),
            (
                UpdateOutcome::Failed(CheckError::HttpStatus(503)),
                Language::Zh,
                "无法读取版本信息（HTTP 503）。",
            ),
            (
                UpdateOutcome::Failed(CheckError::Network("boom".into())),
                Language::En,
                "Cannot reach GitHub. Check your network connection.",
            ),
            (
                UpdateOutcome::Failed(CheckError::Malformed("json")),
                Language::Zh,
                "GitHub 返回的内容无法识别。",
            ),
        ];
        for (outcome, lang, expected) in cases {
            assert_eq!(describe(&outcome, lang), expected, "{lang:?}");
        }
    }

    #[test]
    fn missing_arch_note_only_appears_without_matching_asset() {
        use trafficview_core::i18n::Language;
        let release = parse_latest_release(FIXTURE, "arm64").unwrap();
        let outcome = evaluate(release, &v("1.2.0"), "arm64");
        assert_eq!(
            asset_note(&outcome, Language::Zh),
            "此版本没有适用于 arm64 的安装包。"
        );
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        let outcome = evaluate(release, &v("1.2.0"), "amd64");
        assert_eq!(asset_note(&outcome, Language::Zh), "");
    }

    mod http {
        use super::*;
        use std::io::{Read, Write};

        /// 启动一次性本地服务器并返回 `http://127.0.0.1:<port>` 作为 API base。
        fn serve(status_line: &'static str, headers: &[&'static str], body: String) -> String {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let mut head = format!("HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\n");
            for header in headers {
                head.push_str(header);
                head.push_str("\r\n");
            }
            // 头与体之间只隔一个空行；`headers` 为空时不能多出空行。
            head.push_str(&format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ));
            std::thread::spawn(move || {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
            });
            base
        }

        #[test]
        fn check_reports_available_release() {
            let base = serve("200 OK", &[], FIXTURE.to_owned());
            let outcome = check_direct(&base, "amd64", &v("1.2.0"));
            assert!(
                matches!(outcome, UpdateOutcome::Available { .. }),
                "{outcome:?}"
            );
        }

        #[test]
        fn check_reports_up_to_date() {
            let base = serve("200 OK", &[], FIXTURE.to_owned());
            assert_eq!(
                check_direct(&base, "amd64", &v("1.3.0")),
                UpdateOutcome::UpToDate {
                    version: v("1.3.0")
                }
            );
        }

        #[test]
        fn rate_limited_403_is_distinguished() {
            let base = serve(
                "403 Forbidden",
                &["X-RateLimit-Remaining: 0"],
                String::new(),
            );
            assert_eq!(
                check_direct(&base, "amd64", &v("1.3.0")),
                UpdateOutcome::Failed(CheckError::RateLimited)
            );
        }

        #[test]
        fn other_http_errors_keep_status_code() {
            let base = serve("403 Forbidden", &[], String::new());
            assert_eq!(
                check_direct(&base, "amd64", &v("1.3.0")),
                UpdateOutcome::Failed(CheckError::HttpStatus(403))
            );
            let base = serve("404 Not Found", &[], String::new());
            assert_eq!(
                check_direct(&base, "amd64", &v("1.3.0")),
                UpdateOutcome::Failed(CheckError::HttpStatus(404))
            );
        }

        #[test]
        fn unreachable_server_is_network_error() {
            // 绑定后立刻释放端口，保证连接被拒绝。
            let base = {
                let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                format!("http://{}", listener.local_addr().unwrap())
            };
            assert!(matches!(
                check_direct(&base, "amd64", &v("1.3.0")),
                UpdateOutcome::Failed(CheckError::Network(_))
            ));
        }

        #[test]
        fn api_base_defaults_to_github_and_honors_override() {
            assert_eq!(
                api_base_url_from(None),
                "https://api.github.com/repos/umgsai/TrafficView/releases/latest"
            );
            assert_eq!(
                api_base_url_from(Some("  ")),
                "https://api.github.com/repos/umgsai/TrafficView/releases/latest"
            );
            assert_eq!(
                api_base_url_from(Some("http://127.0.0.1:9/")),
                "http://127.0.0.1:9/releases/latest"
            );
        }
    }
}
