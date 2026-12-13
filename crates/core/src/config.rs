//! v1 配置模型：默认值、校验与 TOML 序列化。
//!
//! 字段一旦发布只允许新增（带 serde 默认值），不重命名、不改单位。

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    env, fmt, fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// 采样间隔允许范围（毫秒）。
pub const SAMPLE_INTERVAL_MIN_MS: u32 = 500;
pub const SAMPLE_INTERVAL_MAX_MS: u32 = 30_000;

/// 悬浮窗透明度允许范围。
pub const OVERLAY_OPACITY_MIN: f32 = 0.1;
pub const OVERLAY_OPACITY_MAX: f32 = 1.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sample_interval_ms: u32,
    /// 空字符串表示自动选择默认路由网卡。
    pub active_interface: String,
    /// false 使用 `MemTotal - MemAvailable`，true 使用 `MemTotal - MemFree`。
    pub memory_include_cache: bool,
    pub interface_blacklist: Vec<String>,
    /// 优先选择的白名单；命中且接口存在时高于默认路由规则。
    pub interface_whitelist: Vec<String>,
    /// 展示速率平滑；历史累计始终使用原始计数器。
    pub network_smoothing: NetworkSmoothing,
    /// `auto` 跟随桌面 portal，`light`/`dark` 强制指定。
    pub theme: ThemeMode,
    /// 界面语言：auto（跟随系统）/ zh / en。
    #[serde(default = "default_language")]
    pub language: String,
    pub history: HistoryConfig,
    /// 应用流量排行的手动显示名：应用标识（通常是可执行文件名）→ 名称。
    pub app_names: BTreeMap<String, String>,
    pub alerts: AlertsConfig,
    pub overlay: OverlayConfig,
    pub plugins: PluginsConfig,
    pub process_traffic: ProcessTrafficConfig,
}

/// 展示速率平滑算法；默认不改变原始速率。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkSmoothing {
    #[default]
    None,
    MovingAverage3,
    Ema,
}

/// 深色/浅色主题选择；默认深色。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Auto,
    Light,
    #[default]
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    /// 分钟明细保留天数；日汇总不受清理影响。
    pub retention_days: u32,
    /// 空字符串表示系统本地时区；也接受 `UTC` 或 `+08:00`。
    pub timezone: String,
    /// 是否按应用累计每日流量；需要特权 helper，默认关闭。
    pub app_usage: bool,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            retention_days: 90,
            timezone: String::new(),
            app_usage: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertsConfig {
    /// 默认不启用任何规则，避免升级后突然打扰用户。
    pub rules: Vec<AlertRule>,
}

/// 子进程插件开关；插件清单位于 XDG data 目录，不在 config.toml 中声明。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsConfig {
    pub enabled: bool,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// 进程级流量后端；默认 off，不连接 system bus、不申请任何权限。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessTrafficBackend {
    #[default]
    Off,
    Ebpf,
    AfPacket,
    Auto,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessTrafficConfig {
    pub backend: ProcessTrafficBackend,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertRule {
    pub enabled: bool,
    /// `cpu_pct`、`mem_pct`、`net_rx_bps`、`net_tx_bps`、`month_bytes`。
    pub metric: String,
    /// `>`、`>=`、`<`、`<=`。
    pub op: String,
    pub threshold: f64,
    /// 连续满足条件的秒数。
    pub duration_s: u32,
    /// 恢复后再次通知的最短间隔秒数。
    pub cooldown_s: u32,
    /// 形如 `23:00-07:00`，可跨午夜；空表示不静默。
    pub quiet_hours: String,
    /// `info`、`warning`、`critical`。
    pub level: String,
}

impl Default for AlertRule {
    fn default() -> Self {
        Self {
            enabled: false,
            metric: "cpu_pct".into(),
            op: ">".into(),
            threshold: 90.0,
            duration_s: 10,
            cooldown_s: 300,
            quiet_hours: String::new(),
            level: "warning".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayItem {
    pub id: String,
    pub label: String,
    pub unit: String,
    /// 模板，`{value}` 会被替换为格式化后的数值。
    pub format: String,
    pub color: String,
    pub visible: bool,
}

/// 速率显示单位。默认字节每秒，保持 M1 行为。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RateUnit {
    #[default]
    Bytes,
    Bits,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionPreset {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub visible: bool,
    pub position: [i32; 2],
    #[serde(default)]
    pub position_preset: PositionPreset,
    pub opacity: f32,
    pub click_through: bool,
    pub always_on_top: bool,
    /// 切换为普通窗口（不设 override_redirect），使窗口管理器将其纳入任务栏。
    pub show_in_taskbar: bool,
    /// 原生皮肤目录；空字符串使用内置固定布局。
    pub skin: String,
    pub units: RateUnit,
    /// CPU 温度传感器 label；空字符串按内置规则自动识别。
    #[serde(default)]
    pub cpu_temp_sensor: String,
    pub items: Vec<DisplayItem>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sample_interval_ms: 1000,
            active_interface: String::new(),
            memory_include_cache: false,
            interface_blacklist: vec![
                "lo".into(),
                "docker*".into(),
                "veth*".into(),
                "br-*".into(),
                "virbr*".into(),
                "tun*".into(),
            ],
            interface_whitelist: Vec::new(),
            network_smoothing: NetworkSmoothing::None,
            theme: ThemeMode::Dark,
            language: default_language(),
            history: HistoryConfig::default(),
            app_names: BTreeMap::new(),
            alerts: AlertsConfig::default(),
            overlay: OverlayConfig::default(),
            plugins: PluginsConfig::default(),
            process_traffic: ProcessTrafficConfig::default(),
        }
    }
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            visible: true,
            position: [40, 40],
            position_preset: PositionPreset::BottomRight,
            opacity: 0.7,
            click_through: false,
            always_on_top: true,
            show_in_taskbar: false,
            skin: String::new(),
            units: RateUnit::Bytes,
            cpu_temp_sensor: String::new(),
            items: default_items(),
        }
    }
}

impl Default for DisplayItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            unit: String::new(),
            format: "{value}".into(),
            color: "#FFFFFF".into(),
            visible: true,
        }
    }
}

fn default_language() -> String {
    "auto".into()
}

fn default_items() -> Vec<DisplayItem> {
    vec![
        DisplayItem {
            id: "net_up".into(),
            label: "↑".into(),
            unit: "B/s".into(),
            format: "{value}".into(),
            color: "#7FD1FF".into(),
            visible: true,
        },
        DisplayItem {
            id: "net_down".into(),
            label: "↓".into(),
            unit: "B/s".into(),
            format: "{value}".into(),
            color: "#8CE99A".into(),
            visible: true,
        },
        DisplayItem {
            id: "cpu".into(),
            label: "CPU".into(),
            unit: "%".into(),
            format: "{value}  {cpu_temp}".into(),
            color: "#FFD43B".into(),
            visible: true,
        },
        DisplayItem {
            id: "mem".into(),
            label: "MEM".into(),
            unit: "%".into(),
            format: "{value}".into(),
            color: "#FFA8A8".into(),
            visible: true,
        },
        DisplayItem {
            id: "cpu_temp".into(),
            label: "TEMP".into(),
            unit: "°C".into(),
            format: "{value}".into(),
            color: "#FFA94D".into(),
            // 默认内联在 cpu 项中；需要独立一行时再设为 visible = true。
            visible: false,
        },
        DisplayItem {
            id: "gpu".into(),
            label: "GPU".into(),
            unit: "%".into(),
            format: "{value}  {gpu_temp}".into(),
            color: "#B197FC".into(),
            visible: true,
        },
        DisplayItem {
            id: "mem_capacity".into(),
            label: String::new(),
            unit: "GiB".into(),
            format: "{value}".into(),
            color: "#FFA8A8".into(),
            visible: true,
        },
    ]
}

impl Config {
    /// 校验配置边界；错误信息可直接展示给用户。
    pub fn validate(&self) -> Result<(), String> {
        if !(SAMPLE_INTERVAL_MIN_MS..=SAMPLE_INTERVAL_MAX_MS).contains(&self.sample_interval_ms) {
            return Err(format!(
                "sample_interval_ms must be within {SAMPLE_INTERVAL_MIN_MS}..={SAMPLE_INTERVAL_MAX_MS}"
            ));
        }
        if !self.overlay.opacity.is_finite()
            || !(OVERLAY_OPACITY_MIN..=OVERLAY_OPACITY_MAX).contains(&self.overlay.opacity)
        {
            return Err(format!(
                "overlay.opacity must be finite within {OVERLAY_OPACITY_MIN}..={OVERLAY_OPACITY_MAX}"
            ));
        }
        if self.overlay.items.is_empty() {
            return Err("overlay.items must not be empty".into());
        }
        let mut seen = HashSet::new();
        for item in &self.overlay.items {
            if item.id.trim().is_empty() {
                return Err("overlay item id must not be empty".into());
            }
            if !seen.insert(item.id.as_str()) {
                return Err(format!("duplicate overlay item id: {}", item.id));
            }
        }
        if !(1..=3650).contains(&self.history.retention_days) {
            return Err("history.retention_days must be within 1..=3650".into());
        }
        if !self.history.timezone.is_empty()
            && self.history.timezone != "UTC"
            && parse_offset_minutes(&self.history.timezone).is_none()
        {
            return Err(format!(
                "history.timezone '{}' must be empty, UTC or +HH:MM/-HH:MM",
                self.history.timezone
            ));
        }
        for (app, name) in &self.app_names {
            if app.trim().is_empty() || name.trim().is_empty() {
                return Err("app_names keys and values must not be empty".into());
            }
        }
        for rule in &self.alerts.rules {
            if !matches!(
                rule.metric.as_str(),
                "cpu_pct" | "mem_pct" | "net_rx_bps" | "net_tx_bps" | "month_bytes"
            ) {
                return Err(format!(
                    "alerts rule metric '{}' is not supported",
                    rule.metric
                ));
            }
            if !matches!(rule.op.as_str(), ">" | ">=" | "<" | "<=") {
                return Err(format!("alerts rule op '{}' is not supported", rule.op));
            }
            if !rule.threshold.is_finite() || rule.threshold < 0.0 {
                return Err("alerts rule threshold must be a non-negative number".into());
            }
            if !matches!(rule.level.as_str(), "info" | "warning" | "critical") {
                return Err(format!(
                    "alerts rule level '{}' is not supported",
                    rule.level
                ));
            }
            if !rule.quiet_hours.is_empty() && !valid_quiet_hours(&rule.quiet_hours) {
                return Err(format!(
                    "alerts rule quiet_hours '{}' must be HH:MM-HH:MM",
                    rule.quiet_hours
                ));
            }
        }
        if !matches!(self.language.as_str(), "auto" | "zh" | "en") {
            return Err(format!(
                "language '{}' must be auto, zh or en",
                self.language
            ));
        }
        Ok(())
    }
}

/// 解析 `+08:00` / `-05:30` 为分钟偏移；不支持 `UTC` 字样。
pub fn parse_offset_minutes(value: &str) -> Option<i32> {
    let (sign, rest) = match value.as_bytes().first()? {
        b'+' => (1, &value[1..]),
        b'-' => (-1, &value[1..]),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: i32 = hours.parse().ok()?;
    let minutes: i32 = minutes.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(sign * (hours * 60 + minutes))
}

/// 校验 `HH:MM-HH:MM`；允许跨午夜。
pub fn valid_quiet_hours(value: &str) -> bool {
    let Some((start, end)) = value.split_once('-') else {
        return false;
    };
    parse_hhmm(start).is_some() && parse_hhmm(end).is_some()
}

/// 解析 `HH:MM` 为当日分钟数。
pub fn parse_hhmm(value: &str) -> Option<u32> {
    let (hours, minutes) = value.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: u32 = hours.parse().ok()?;
    let minutes: u32 = minutes.parse().ok()?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Parse(toml::de::Error),
    Serialize(toml::ser::Error),
    Invalid(String),
    NoConfigDir,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "config I/O error: {error}"),
            Self::Parse(error) => write!(f, "invalid config TOML: {error}"),
            Self::Serialize(error) => write!(f, "cannot encode config: {error}"),
            Self::Invalid(message) => write!(f, "invalid config: {message}"),
            Self::NoConfigDir => write!(f, "neither XDG_CONFIG_HOME nor HOME is set"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Parse(error) => Some(error),
            Self::Serialize(error) => Some(error),
            Self::Invalid(_) | Self::NoConfigDir => None,
        }
    }
}

impl From<io::Error> for ConfigError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<toml::de::Error> for ConfigError {
    fn from(error: toml::de::Error) -> Self {
        Self::Parse(error)
    }
}

impl From<toml::ser::Error> for ConfigError {
    fn from(error: toml::ser::Error) -> Self {
        Self::Serialize(error)
    }
}

/// XDG 配置文件的读写边界：校验、原子替换、不覆盖损坏文件。
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `$XDG_CONFIG_HOME/trafficview/config.toml`，未设置时 `$HOME/.config/...`。
    pub fn xdg() -> Result<Self, ConfigError> {
        if let Some(dir) = env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
            return Ok(Self::at(
                PathBuf::from(dir).join("trafficview").join("config.toml"),
            ));
        }
        let home = env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .ok_or(ConfigError::NoConfigDir)?;
        Ok(Self::at(
            PathBuf::from(home)
                .join(".config")
                .join("trafficview")
                .join("config.toml"),
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Config, ConfigError> {
        let text = fs::read_to_string(&self.path)?;
        let mut config: Config = toml::from_str(&text)?;
        // Upgrade existing GPU layouts while retaining an explicit hidden capacity item.
        if !config
            .overlay
            .items
            .iter()
            .any(|item| item.id == "mem_capacity")
        {
            if let Some(index) = config
                .overlay
                .items
                .iter()
                .position(|item| item.id == "gpu")
            {
                let capacity = default_items()
                    .into_iter()
                    .find(|item| item.id == "mem_capacity")
                    .unwrap();
                config.overlay.items.insert(index + 1, capacity);
            }
        }
        config.validate().map_err(ConfigError::Invalid)?;
        Ok(config)
    }

    /// 文件缺失时写入默认配置；已存在但损坏时返回错误且不改动原文件。
    pub fn load_or_create(&self) -> Result<Config, ConfigError> {
        match self.load() {
            Ok(config) => Ok(config),
            Err(ConfigError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                let config = Config::default();
                self.save(&config)?;
                Ok(config)
            }
            Err(error) => Err(error),
        }
    }

    /// 校验 → 同目录临时文件 → fsync → rename → 父目录 fsync。
    pub fn save(&self, config: &Config) -> Result<(), ConfigError> {
        config.validate().map_err(ConfigError::Invalid)?;
        let text = toml::to_string_pretty(config)?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.temp_path();
        let write = (|| -> io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            use io::Write;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })();
        if let Err(error) = write {
            let _ = fs::remove_file(&tmp);
            return Err(error.into());
        }
        if let Err(error) = fs::rename(&tmp, &self.path) {
            let _ = fs::remove_file(&tmp);
            return Err(error.into());
        }
        if let Some(parent) = self.path.parent() {
            if let Ok(dir) = fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }

    fn temp_path(&self) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "config.toml".into());
        self.path
            .with_file_name(format!(".{name}.tmp.{}.{nonce}", std::process::id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_defaults_to_auto_and_validates() {
        assert_eq!(Config::default().language, "auto");
        let mut cfg = Config {
            language: "zh".into(),
            ..Config::default()
        };
        assert!(cfg.validate().is_ok());
        cfg.language = "fr".into();
        assert!(cfg.validate().is_err());

        // 旧配置缺 language 字段时回退 auto。
        let old = toml::from_str::<Config>("sample_interval_ms = 1000").unwrap();
        assert_eq!(old.language, "auto");
    }

    #[test]
    fn defaults_match_mvp_contract() {
        let cfg = Config::default();
        assert_eq!(cfg.sample_interval_ms, 1000);
        assert_eq!(cfg.active_interface, "");
        assert!(cfg.overlay.visible);
        assert_eq!(cfg.overlay.opacity, 0.7);
        assert_eq!(cfg.overlay.units, RateUnit::Bytes);
        assert!(cfg.overlay.skin.is_empty());
        assert_eq!(
            cfg.process_traffic.backend,
            ProcessTrafficBackend::Off,
            "process traffic must stay off by default"
        );
    }

    #[test]
    fn rejects_invalid_values() {
        let cfg = Config {
            sample_interval_ms: 100,
            ..Config::default()
        };
        assert!(cfg.validate().is_err());
        let cfg = Config {
            overlay: OverlayConfig {
                opacity: 1.1,
                ..OverlayConfig::default()
            },
            ..Config::default()
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn rejects_duplicate_or_empty_item_ids() {
        let mut cfg = Config::default();
        cfg.overlay.items[1].id = cfg.overlay.items[0].id.clone();
        assert!(cfg.validate().is_err());
        cfg = Config::default();
        cfg.overlay.items[0].id = "  ".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn toml_round_trip_preserves_display_items() {
        let cfg = Config::default();
        let decoded: Config = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(decoded, cfg);
        assert_eq!(
            decoded
                .overlay
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            [
                "net_up",
                "net_down",
                "cpu",
                "mem",
                "cpu_temp",
                "gpu",
                "mem_capacity"
            ]
        );
    }

    #[test]
    fn app_usage_is_off_by_default_and_aliases_round_trip() {
        let mut config = Config::default();
        assert!(!config.history.app_usage);
        assert!(config.app_names.is_empty());
        config.history.app_usage = true;
        config.app_names.insert("wechat".into(), "微信".into());
        let text = toml::to_string(&config).unwrap();
        let loaded: Config = toml::from_str(&text).unwrap();
        assert!(loaded.history.app_usage);
        assert_eq!(
            loaded.app_names.get("wechat").map(String::as_str),
            Some("微信")
        );

        // 旧版本写出的配置没有这两个字段，仍然可以读取。
        let legacy = text
            .lines()
            .filter(|line| !line.contains("app_usage") && !line.starts_with("wechat"))
            .collect::<Vec<_>>()
            .join("\n");
        let loaded: Config = toml::from_str(&legacy).unwrap();
        assert!(!loaded.history.app_usage);
        assert!(loaded.app_names.is_empty());

        let mut invalid = Config::default();
        invalid.app_names.insert(" ".into(), "x".into());
        assert!(invalid.validate().unwrap_err().contains("app_names"));
    }

    #[test]
    fn overlay_defaults_to_automatic_cpu_sensor() {
        let cfg = Config::default();
        assert_eq!(cfg.overlay.cpu_temp_sensor, "");
        let item = cfg
            .overlay
            .items
            .iter()
            .find(|item| item.id == "cpu_temp")
            .expect("default cpu_temp item");
        assert_eq!(
            item,
            &DisplayItem {
                id: "cpu_temp".into(),
                label: "TEMP".into(),
                unit: "°C".into(),
                format: "{value}".into(),
                color: "#FFA94D".into(),
                visible: false,
            }
        );
        // 默认把温度内联进 cpu / gpu 项，独立 cpu_temp 项保持隐藏。
        let cpu = cfg
            .overlay
            .items
            .iter()
            .find(|item| item.id == "cpu")
            .expect("default cpu item");
        assert_eq!(cpu.format, "{value}  {cpu_temp}");
        let gpu = cfg
            .overlay
            .items
            .iter()
            .find(|item| item.id == "gpu")
            .expect("default gpu item");
        assert_eq!(gpu.format, "{value}  {gpu_temp}");
    }

    #[test]
    fn legacy_overlay_config_without_cpu_sensor_still_loads() {
        // 旧版完整 4 项 overlay：缺少 cpu_temp_sensor 字段与 cpu_temp 数组项。
        let text = r##"
            [overlay]
            opacity = 0.7

            [[overlay.items]]
            id = "net_up"
            label = "↑"
            unit = "B/s"
            format = "{value}"
            color = "#7FD1FF"
            visible = true

            [[overlay.items]]
            id = "net_down"
            label = "↓"
            unit = "B/s"
            format = "{value}"
            color = "#8CE99A"
            visible = true

            [[overlay.items]]
            id = "cpu"
            label = "CPU"
            unit = "%"
            format = "{value}"
            color = "#FFD43B"
            visible = true

            [[overlay.items]]
            id = "mem"
            label = "MEM"
            unit = "%"
            format = "{value}"
            color = "#FFA8A8"
            visible = true
        "##;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.overlay.cpu_temp_sensor, "");
        assert_eq!(cfg.overlay.items.len(), 4);
        assert!(!cfg.overlay.items.iter().any(|item| item.id == "cpu_temp"));
    }
}
