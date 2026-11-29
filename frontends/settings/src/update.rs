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
}
