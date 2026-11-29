# 实施计划：设置界面「检查更新」（切片 A）

> 设计依据：[2026-11-29-settings-update-design.md](../specs/2026-11-29-settings-update-design.md)
> 工作区：分支 `feat/settings-update-check`，worktree `.worktrees/update-check`
> 纪律：每个任务严格 RED → GREEN → REFACTOR，循环结束全绿后提交；提交信息用中文 conventional commit。

## 0. 构建命令约定

本机把工具链与 cargo 缓存放在工作区外，所有 cargo 命令统一使用下面的前缀（下文记作 `$CARGO`）：

```bash
cd /home/Shang/workspace/TrafficView/.worktrees/update-check
export PATH="/home/Shang/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH"
```

- 设置界面 workspace：`$CARGO <cmd> --manifest-path frontends/settings/Cargo.toml`
- 根 workspace 测试：`dbus-run-session -- $CARGO test --workspace`

## 1. 任务总览

| 任务 | 目标 | 性质 |
|---|---|---|
| 1 | 资产文件名与 deb 版本解析（纯函数） | TDD |
| 2 | Release JSON 解析（纯函数） | TDD |
| 3 | 版本比较、日期与状态文案（纯函数） | TDD |
| 4 | HTTP 获取 + 本地假服务器集成测试 | TDD |
| 5 | dpkg 架构与已安装版本（子进程封装） | TDD |
| 6 | 中英文案表 | TDD |
| 7 | 「关于」页界面接线 | 手工验收 |
| 8 | 文档与完整质量门 | 验证 |

所有 Rust 逻辑集中在 `frontends/settings/src/update.rs`；`window.rs` 只做控件绑定。

## 2. 新增依赖

`frontends/settings/Cargo.toml` 的 `[dependencies]` 追加：

```toml
# 「关于」页检查更新：同步 HTTP 客户端，rustls + 内置 Mozilla 根证书，不新增系统库依赖。
ureq = { version = "3", default-features = false, features = ["rustls"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
semver = "1"
```

`main.rs` 增加 `mod update;`。

## 3. 任务细节

### 任务 1：资产文件名与 deb 版本解析

- 文件：`frontends/settings/src/update.rs`（新建）
- RED：先写测试并运行，确认因函数不存在而编译失败：

```rust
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
}
```

- GREEN：在文件顶部（`tests` 模块之前）写实现：

```rust
//! 检查 GitHub Releases 是否有新版本。
//!
//! 切片 A 只做「检查 + 前往下载」：不下载安装包、不校验、不提权、不重启。
//! 无 IO 的纯函数集中在文件前半部分并配单元测试；HTTP 与 dpkg 子进程在后半部分。

use semver::Version;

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
```

- 验证：`$CARGO test --manifest-path frontends/settings/Cargo.toml update::tests` 全绿。
- 提交：`feat(settings): 解析 Release 资产文件名与 deb 版本号`

### 任务 2：Release JSON 解析

- 文件：`frontends/settings/src/update.rs`
- RED：在 `tests` 模块追加。夹具取自真实 `v1.3.0` 响应并删去无关字段：

```rust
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
        assert_eq!(release.asset.as_deref(), Some("trafficview_1.3.0-1_amd64.deb"));
        assert_eq!(release.html_url, "https://github.com/umgsai/TrafficView/releases/tag/v1.3.0");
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
        let body = FIXTURE.replace("\"v1.3.0\"", "\"1.3.0\"").replace("trafficview_1.3.0-1", "trafficview_1.4.0-1");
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
        assert_eq!(parse_latest_release(body, "amd64"), Err(CheckError::Malformed("no deb asset")));
    }

    #[test]
    fn release_without_html_url_is_malformed() {
        assert_eq!(parse_latest_release("{}", "amd64"), Err(CheckError::Malformed("json")));
        assert_eq!(parse_latest_release("not json", "amd64"), Err(CheckError::Malformed("json")));
    }
```

- GREEN：在 `tests` 模块之前追加类型与函数（任务 1 依赖按需补 `use serde::Deserialize;`）：

```rust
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
```

- 验证：同任务 1 命令，全绿。
- 提交：`feat(settings): 解析 GitHub Release 响应`

### 任务 3：版本比较、日期与状态文案

- 文件：`frontends/settings/src/update.rs`；文案在任务 6 才加进 i18n 表，本任务的测试先断言**英文文案**会因 key 缺失而回退为 key 本身——所以本任务只测结构与日期，文案测试放在任务 6。
- RED：

```rust
    #[test]
    fn newer_release_is_available() {
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        let outcome = evaluate(release, &v("1.2.0"), "amd64");
        assert!(matches!(outcome, UpdateOutcome::Available { release, .. } if release.version == v("1.3.0")));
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
        assert!(matches!(evaluate(release, &v("1.9.0"), "amd64"), UpdateOutcome::Available { .. }));
    }

    #[test]
    fn publish_date_is_utc_calendar_day() {
        assert_eq!(publish_date("2026-11-29T23:30:00Z"), "2026-11-29");
        assert_eq!(publish_date("2026-11-29T10:09:46+08:00"), "2026-11-29");
        assert_eq!(publish_date("bad"), "bad");
        assert_eq!(publish_date(""), "");
    }
```

- GREEN：

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    UpToDate {
        version: Version,
    },
    Available {
        release: ReleaseInfo,
        arch: String,
    },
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
```

- 验证：测试全绿；`$CARGO clippy --manifest-path frontends/settings/Cargo.toml --all-targets -- -D warnings` 无警告。
- 提交：`feat(settings): 比较本地与最新版本`

### 任务 4：HTTP 获取与假服务器

- 文件：`frontends/settings/src/update.rs`
- RED（`tests` 模块内新增 `mod http` 与辅助函数 `serve`，用本地 `TcpListener` 代替 GitHub，**不访问网络**；假服务器测试调用直连版 `check_direct`，因为 ureq 默认跟随 `http_proxy` 等环境变量，开发机若配了代理会让 `127.0.0.1` 的请求绕道代理）：

```rust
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
            let Ok((mut stream, _)) = listener.accept() else { return };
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
        assert!(matches!(outcome, UpdateOutcome::Available { .. }));
    }

    #[test]
    fn check_reports_up_to_date() {
        let base = serve("200 OK", &[], FIXTURE.to_owned());
        assert_eq!(check_direct(&base, "amd64", &v("1.3.0")), UpdateOutcome::UpToDate { version: v("1.3.0") });
    }

    #[test]
    fn rate_limited_403_is_distinguished() {
        let base = serve("403 Forbidden", &["X-RateLimit-Remaining: 0"], String::new());
        assert_eq!(check_direct(&base, "amd64", &v("1.3.0")), UpdateOutcome::Failed(CheckError::RateLimited));
    }

    #[test]
    fn other_http_errors_keep_status_code() {
        let base = serve("403 Forbidden", &[], String::new());
        assert_eq!(check_direct(&base, "amd64", &v("1.3.0")), UpdateOutcome::Failed(CheckError::HttpStatus(403)));
        let base = serve("404 Not Found", &[], String::new());
        assert_eq!(check_direct(&base, "amd64", &v("1.3.0")), UpdateOutcome::Failed(CheckError::HttpStatus(404)));
    }

    #[test]
    fn unreachable_server_is_network_error() {
        // 绑定后立刻释放端口，保证连接被拒绝。
        let base = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        assert!(matches!(check_direct(&base, "amd64", &v("1.3.0")), UpdateOutcome::Failed(CheckError::Network(_))));
    }

    #[test]
    fn api_base_defaults_to_github_and_honors_override() {
        assert_eq!(api_base_url_from(None), "https://api.github.com/repos/umgsai/TrafficView/releases/latest");
        assert_eq!(api_base_url_from(Some("  ")), "https://api.github.com/repos/umgsai/TrafficView/releases/latest");
        assert_eq!(api_base_url_from(Some("http://127.0.0.1:9/")), "http://127.0.0.1:9/releases/latest");
    }
```

- GREEN（追加在纯函数层之后；`use` 增加 `std::time::Duration`）：

```rust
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
        .header("User-Agent", concat!("trafficview-settings/", env!("CARGO_PKG_VERSION")))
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
```

- 注意：`architecture()` 与 `installed_version()` 在任务 5 实现；本任务先让它们编译失败是不允许的「假红」。处理办法：本任务 GREEN 时先写**最小桩** `fn architecture() -> Option<String> { None }` 与 `fn installed_version() -> Option<Version> { None }`，任务 5 再用 TDD 替换为真实实现。
- 验证：测试全绿（`check_now` 不在单测中调用，避免访问真实网络）；clippy 无警告。
- 提交：`feat(settings): 经 HTTP 查询最新 Release`

### 任务 5：读取本机架构与已安装版本

- 文件：`frontends/settings/src/update.rs`
- RED：

```rust
    #[test]
    fn installed_version_requires_installed_status() {
        assert_eq!(installed_version_from_query("install ok installed\t1.2.0-1\n"), Some(v("1.2.0")));
        // 已卸载仅剩配置（rc）的包不算已安装。
        assert_eq!(installed_version_from_query("deinstall ok config-files\t1.2.0-1"), None);
        assert_eq!(installed_version_from_query(""), None);
    }
```

- GREEN：用下面内容替换任务 4 的两个桩：

```rust
const PACKAGE: &str = "trafficview";

/// 解析 `dpkg-query --show --showformat='${Status}\t${Version}'` 的输出。
pub fn installed_version_from_query(output: &str) -> Option<Version> {
    let (status, version) = output.trim().split_once('\t')?;
    (status == "install ok installed").then(|| upstream_version(version)).flatten()
}

/// 运行 dpkg 系工具并返回去掉首尾空白的 stdout；命令不存在或退出码非 0 时为 `None`。
fn dpkg_output(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program).args(args).output().ok()?;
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
```

- 注意：查询必须用独立的 `dpkg-query` 可执行文件；`dpkg --query` 不是有效选项（本机实测报「未知选项 --query」）。

- 验证：测试全绿。另做一次本机抽查：临时在 `tests` 里加
  `#[test] fn local_machine_sanity() { eprintln!("{:?} {:?}", architecture(), installed_version()); }`，
  用 `$CARGO test --manifest-path frontends/settings/Cargo.toml local_machine_sanity -- --nocapture` 运行，
  本机应输出 `Some("amd64") Some(1.2.0)`（已装 1.2.0-1）；**看完即删，不提交**。
- 提交：`feat(settings): 读取 dpkg 架构与已安装版本`

### 任务 6：中英文案

- 文件：`crates/core/src/i18n.rs`（ZH 表第 225 行 `settings.about.github` 之后、EN 表第 389 行之后各追加同样的 12 条）、`frontends/settings/src/update.rs`
- RED（i18n 已有守卫）：`dbus-run-session -- $CARGO test -p trafficview-core i18n` 中 `translation_table_is_complete` 应因 161 ≠ 173 而失败——先把断言改为 173 再跑，确认它红；同时在 `update.rs` 测试模块追加：

```rust
    #[test]
    fn status_texts_cover_every_outcome_in_both_languages() {
        use trafficview_core::i18n::Language;
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        let cases = [
            (UpdateOutcome::UpToDate { version: v("1.3.0") }, Language::Zh, "已是最新版本 1.3.0。"),
            (UpdateOutcome::UpToDate { version: v("1.3.0") }, Language::En, "You are on the latest version 1.3.0."),
            (evaluate(release.clone(), &v("1.2.0"), "amd64"), Language::Zh, "发现新版本 1.3.0，发布于 2026-11-29。"),
            (UpdateOutcome::Failed(CheckError::RateLimited), Language::En, "Too many requests. Please try again later."),
            (UpdateOutcome::Failed(CheckError::HttpStatus(503)), Language::Zh, "无法读取版本信息（HTTP 503）。"),
            (UpdateOutcome::Failed(CheckError::Network("boom".into())), Language::En, "Cannot reach GitHub. Check your network connection."),
            (UpdateOutcome::Failed(CheckError::Malformed("json")), Language::Zh, "GitHub 返回的内容无法识别。"),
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
        assert_eq!(asset_note(&outcome, Language::Zh), "此版本没有适用于 arm64 的安装包。");
        let release = parse_latest_release(FIXTURE, "amd64").unwrap();
        let outcome = evaluate(release, &v("1.2.0"), "amd64");
        assert_eq!(asset_note(&outcome, Language::Zh), "");
    }
```

- GREEN：i18n 追加（ZH）：

```rust
    ("settings.update.group", "软件更新"),
    ("settings.update.idle", "尚未检查是否有新版本。"),
    ("settings.update.checking", "正在检查…"),
    ("settings.update.up_to_date", "已是最新版本 {version}。"),
    ("settings.update.available", "发现新版本 {version}，发布于 {date}。"),
    ("settings.update.no_package", "此版本没有适用于 {arch} 的安装包。"),
    ("settings.update.check", "检查更新"),
    ("settings.update.download", "前往下载"),
    ("settings.update.error_network", "无法连接到 GitHub，请检查网络。"),
    ("settings.update.error_rate_limited", "请求过于频繁，请稍后再试。"),
    ("settings.update.error_status", "无法读取版本信息（HTTP {code}）。"),
    ("settings.update.error_malformed", "GitHub 返回的内容无法识别。"),
```

  （EN）：

```rust
    ("settings.update.group", "Software updates"),
    ("settings.update.idle", "Updates have not been checked yet."),
    ("settings.update.checking", "Checking…"),
    ("settings.update.up_to_date", "You are on the latest version {version}."),
    ("settings.update.available", "Version {version} is available, released on {date}."),
    ("settings.update.no_package", "This release has no package for {arch}."),
    ("settings.update.check", "Check for updates"),
    ("settings.update.download", "Go to download"),
    ("settings.update.error_network", "Cannot reach GitHub. Check your network connection."),
    ("settings.update.error_rate_limited", "Too many requests. Please try again later."),
    ("settings.update.error_status", "Cannot read release information (HTTP {code})."),
    ("settings.update.error_malformed", "GitHub returned an unreadable response."),
```

  `update.rs` 追加（`use trafficview_core::i18n::{tr, trf, Language};`）：

```rust
/// 状态行文案；界面层只负责把返回值放进标签。
pub fn describe(outcome: &UpdateOutcome, lang: Language) -> String {
    match outcome {
        UpdateOutcome::UpToDate { version } => trf(lang, "settings.update.up_to_date", &[("version", &version.to_string())]),
        UpdateOutcome::Available { release, .. } => trf(
            lang,
            "settings.update.available",
            &[("version", &release.version.to_string()), ("date", publish_date(&release.published_at))],
        ),
        UpdateOutcome::Failed(CheckError::Network(_)) => tr(lang, "settings.update.error_network").to_owned(),
        UpdateOutcome::Failed(CheckError::RateLimited) => tr(lang, "settings.update.error_rate_limited").to_owned(),
        UpdateOutcome::Failed(CheckError::HttpStatus(code)) => {
            trf(lang, "settings.update.error_status", &[("code", &code.to_string())])
        }
        UpdateOutcome::Failed(CheckError::Malformed(_)) => {
            tr(lang, "settings.update.error_malformed").to_owned()
        }
    }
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
```

- 验证：`dbus-run-session -- $CARGO test -p trafficview-core` 与设置界面测试全绿；`zh_and_en_tables_have_identical_keys`、`translation_table_is_complete`（断言改为 173）通过。
- 提交：`feat(i18n): 检查更新的中英文案`

### 任务 7：「关于」页界面接线

- 文件：`frontends/settings/src/window.rs`
- 改法（无自动化测试，逐处手工落地）：
  1. 导入：第 13 行下方加 `use crate::update::{self, UpdateOutcome};`。
  2. `AppState`（第 144 行结构体）追加字段：

     ```rust
     // About / 软件更新
     update_check: gtk::Button,
     update_spinner: gtk::Spinner,
     update_status: gtk::Label,
     update_download: gtk::LinkButton,
     update_notes: gtk::Label,
     update_tx: async_channel::Sender<UpdateOutcome>,
     ```

  3. `impl AppState` 内新增两个方法（放在 `handle_event` 之前）：

     ```rust
     fn start_update_check(&self) {
         self.update_spinner.start();
         self.update_check.set_sensitive(false);
         self.update_status.set_text(tr(self.lang, "settings.update.checking"));
         let tx = self.update_tx.clone();
         std::thread::Builder::new()
             .name("trafficview-settings-update".into())
             .spawn(move || {
                 let _ = tx.send_blocking(update::check_now());
             })
             .expect("spawn update check thread");
     }

     fn handle_update(&self, outcome: UpdateOutcome) {
         self.update_spinner.stop();
         self.update_check.set_sensitive(true);
         let mut status = update::describe(&outcome, self.lang);
         let note = update::asset_note(&outcome, self.lang);
         if !note.is_empty() {
             status = format!("{status} {note}");
         }
         self.update_status.set_text(&status);
         if let UpdateOutcome::Available { release, .. } = &outcome {
             self.update_download.set_uri(&release.html_url);
             self.update_download.set_visible(true);
             self.update_notes.set_text(&release.notes);
             self.update_notes.set_visible(!release.notes.is_empty());
         } else {
             self.update_download.set_visible(false);
             self.update_notes.set_visible(false);
         }
     }
     ```

  4. 「关于」页：在 `about.add(&g_identity);`（第 1479 行）之后插入：

     ```rust
     // ---- 软件更新：手动检查 GitHub Releases；只跳转发布页，不下载安装 ----
     let g_update = adw::PreferencesGroup::new();
     g_update.set_title(tr(lang, "settings.update.group"));
     let update_status = gtk::Label::new(Some(tr(lang, "settings.update.idle")));
     update_status.set_wrap(true);
     update_status.set_hexpand(true);
     update_status.set_xalign(0.0);
     let update_spinner = gtk::Spinner::new();
     let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
     status_row.append(&update_spinner);
     status_row.append(&update_status);
     let update_check = gtk::Button::with_label(tr(lang, "settings.update.check"));
     let update_download = gtk::LinkButton::with_label("", tr(lang, "settings.update.download"));
     update_download.set_valign(gtk::Align::Center);
     update_download.set_visible(false);
     let action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
     action_row.append(&update_check);
     action_row.append(&update_download);
     let update_notes = gtk::Label::new(None);
     update_notes.set_wrap(true);
     update_notes.set_xalign(0.0);
     update_notes.set_selectable(true);
     update_notes.set_ellipsize(gtk::pango::EllipsizeMode::End);
     update_notes.set_lines(16);
     update_notes.set_visible(false);
     let update_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
     update_box.append(&status_row);
     update_box.append(&action_row);
     update_box.append(&update_notes);
     g_update.add(&update_box);
     about.add(&g_update);
     ```

  5. 构造 `AppState`（第 1530 行附近）：在 `let (history_intent, history_intent_rx) = ...` 之后加 `let (update_tx, update_rx) = async_channel::unbounded::<UpdateOutcome>();`，并在结构体字面量 `editable: editable.clone(),` 之后追加：

     ```rust
     update_check: update_check.clone(),
     update_spinner: update_spinner.clone(),
     update_status: update_status.clone(),
     update_download: update_download.clone(),
     update_notes: update_notes.clone(),
     update_tx: update_tx.clone(),
     ```

  6. 事件回主线程（紧接现有「事件派发到主线程」的 `spawn_local` 之后）：

     ```rust
     let state_for_updates = state.clone();
     glib::MainContext::default().spawn_local(async move {
         while let Ok(outcome) = update_rx.recv().await {
             state_for_updates.borrow().handle_update(outcome);
         }
     });
     ```

  7. 按钮接线（放在「控件变更标记 dirty」那段之前）：

     ```rust
     let state_for_check = state.clone();
     update_check.connect_clicked(move |_| state_for_check.borrow().start_update_check());
     ```

- 文件头注释第 3 行「七个页面」不变；「不提供自动提权/pkexec 按钮」仍成立。
- 验证：
  1. `$CARGO fmt --manifest-path frontends/settings/Cargo.toml && $CARGO clippy --manifest-path frontends/settings/Cargo.toml --all-targets -- -D warnings && $CARGO test --manifest-path frontends/settings/Cargo.toml` 全绿。
  2. 真实网络：`$CARGO run --manifest-path frontends/settings/Cargo.toml`，打开「关于」页点「检查更新」；本机已装 1.2.0-1、最新 1.3.0，应显示「发现新版本 1.3.0，发布于 2026-11-29。」、发行说明与「前往下载」，点击后浏览器打开发布页。
  3. 限流分支：`TRAFFICVIEW_UPDATE_API_URL=http://127.0.0.1:9 $CARGO run ...`，应显示「无法连接到 GitHub，请检查网络。」
  4. 切换 `language` 为 `en` 重开窗口，确认英文文案。
- 提交：`feat(settings): 关于页增加检查更新`

### 任务 8：文档与完整质量门

- 文件：`README.md`、`docs/project-status.md`
- 改法：
  - README「当前能力」列表在「设置界面」条目后追加一条：`- **检查更新**：设置界面「关于」页可检查 GitHub Releases 是否有新版本，有则打开发布页；仅手动触发，不含下载与安装。`
  - `docs/project-status.md` 的「一句话」段末补一句：「1.4.0 开发中：设置界面新增检查更新（只检查与跳转）。」并在「从这里继续」第 3 条后追加一条：「发布 1.4.0（检查更新）：升版本号、changelog、发行说明。」
- 验证（完整质量门，与 `build-deb.sh` 一致）：

  ```bash
  $CARGO fmt --all -- --check
  $CARGO clippy --workspace --all-targets -- -D warnings
  dbus-run-session -- $CARGO test --workspace
  $CARGO fmt --manifest-path frontends/settings/Cargo.toml -- --check
  $CARGO clippy --manifest-path frontends/settings/Cargo.toml --all-targets -- -D warnings
  $CARGO test --manifest-path frontends/settings/Cargo.toml
  ```

- 提交：`docs: 记录设置界面检查更新功能`

## 4. 明确不做

- 不改 `crates/daemon`、D-Bus 契约、`config.toml`。
- 不做下载、校验、提权安装、重启（切片 B）。
- 不做后台自动检查、托盘菜单入口。
- 不升版本号、不写 changelog 与发行说明：留到收尾时由项目所有者决定。
