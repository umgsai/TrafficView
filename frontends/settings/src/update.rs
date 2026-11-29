//! 检查 GitHub Releases 是否有新版本。
//!
//! 切片 A 只做「检查 + 前往下载」：不下载安装包、不校验、不提权、不重启。
//! 无 IO 的纯函数集中在文件前半部分并配单元测试；HTTP 与 dpkg 子进程在后半部分。

use semver::Version;
use serde::Deserialize;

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
        assert_eq!(
            upstream_version("1.2.0-1").unwrap().pre.as_str(),
            ""
        );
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
}
