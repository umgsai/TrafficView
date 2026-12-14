//! 独立 D-Bus 客户端：在后台 tokio 线程中维护与 daemon 的连接。
//!
//! - 连接失败/丢失时退避重连，并通过 `ClientEvent::Disconnected` 通知 UI 禁用控件。
//! - 初始拉取 `GetConfig`、`Interfaces`、`CollectorStatus`；之后监听 `ConfigChanged`
//!   信号刷新，使其它前端（CLI/tray）的修改在设置窗口中实时反映。
//! - 所有保存走 `UpdateConfig`，设置界面**绝不**直接写 daemon 配置文件。
//! - UI 与 worker 通过 `async_channel`（UI→worker）和 `glib::Sender`（worker→UI）解耦；
//!   GTK 控件只在主线程被修改。

use std::{collections::HashMap, time::Duration};

use futures_util::StreamExt;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, Proxy};

use crate::config_model::{from_dbus, to_update_dbus, UiConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceTrafficView {
    pub name: String,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyTrafficDayView {
    pub date: String,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodTotalView {
    pub start: String,
    pub end: String,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficOverviewView {
    pub today: PeriodTotalView,
    pub week: PeriodTotalView,
    pub month: PeriodTotalView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficRangeView {
    pub scope: String,
    pub start: String,
    pub end: String,
    pub rx: u64,
    pub tx: u64,
    pub days: Vec<DailyTrafficDayView>,
    pub interfaces: Vec<InterfaceTrafficView>,
}

/// 某天某个应用的流量。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUsageRowView {
    pub id: String,
    pub name: String,
    pub rx: u64,
    pub tx: u64,
}

/// `GetAppUsage` 的结果；`status` 为 ok | no_data | disabled | unavailable。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUsageView {
    pub date: String,
    pub status: String,
    pub reason: String,
    pub apps: Vec<AppUsageRowView>,
    pub total_rx: u64,
    pub total_tx: u64,
    pub attributed_rx: u64,
    pub attributed_tx: u64,
    pub unattributed_rx: u64,
    pub unattributed_tx: u64,
}

pub const BUS_NAME: &str = "com.trafficview.Daemon1";
pub const PATH: &str = "/com/trafficview/Daemon1";
pub const INTERFACE: &str = "com.trafficview.Daemon1";

/// UI 发往后台 worker 的命令。
pub enum DbusCommand {
    /// 重新拉取配置与采集器状态。
    Refresh,
    /// 查询今日/本周/本月合计。
    QueryTrafficOverview,
    /// 查询日/周/月区间的逐日与按网卡明细。
    QueryTrafficRange(String, String),
    /// 查询某天的应用流量排行。
    QueryAppUsage(String),
    /// 提交一次完整的 `UpdateConfig`。
    UpdateConfig(HashMap<String, OwnedValue>),
    /// 退出 worker 线程。
    Quit,
}

/// worker 发往 UI 主线程的事件。
/// 各变体大小差异较大，但事件通道吞吐低，允许该 lint。
#[allow(clippy::large_enum_variant)]
pub enum ClientEvent {
    Connected,
    Disconnected(String),
    Config(UiConfig),
    Interfaces(Vec<String>),
    CollectorStatus(HashMap<String, OwnedValue>),
    TrafficOverview(Result<TrafficOverviewView, String>),
    /// 区间查询结果附带请求参数，供 UI 丢弃迟到响应。
    TrafficRange(String, String, Result<TrafficRangeView, String>),
    /// 应用排行的查询结果附带日期，供 UI 丢弃迟到响应。
    AppUsage(String, Result<AppUsageView, String>),
    /// `UpdateConfig` 的结果：成功为空，失败为 daemon 返回的可展示原因。
    UpdateResult(Result<(), String>),
}

/// 持有命令通道；drop 时通知 worker 退出。
pub struct DaemonClient {
    command_tx: async_channel::Sender<DbusCommand>,
}

impl DaemonClient {
    /// 启动后台线程；`event_tx` 用于把事件送回 GTK 主上下文。
    pub fn start(event_tx: async_channel::Sender<ClientEvent>) -> Self {
        let (command_tx, command_rx) = async_channel::unbounded();
        std::thread::Builder::new()
            .name("trafficview-settings-dbus".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(error) => {
                        let _ = event_tx.try_send(ClientEvent::Disconnected(format!(
                            "cannot start runtime: {error}"
                        )));
                        return;
                    }
                };
                runtime.block_on(worker_loop(command_rx, event_tx));
            })
            .expect("spawn dbus worker thread");
        Self { command_tx }
    }

    pub fn refresh(&self) {
        let _ = self.command_tx.try_send(DbusCommand::Refresh);
    }

    pub fn query_traffic_overview(&self) {
        let _ = self.command_tx.try_send(DbusCommand::QueryTrafficOverview);
    }

    pub fn query_app_usage(&self, date: &str) {
        let _ = self
            .command_tx
            .try_send(DbusCommand::QueryAppUsage(date.to_owned()));
    }

    pub fn query_traffic_range(&self, scope: &str, anchor: &str) {
        let _ = self.command_tx.try_send(DbusCommand::QueryTrafficRange(
            scope.to_owned(),
            anchor.to_owned(),
        ));
    }

    pub fn update_config(&self, cfg: &UiConfig) {
        let map = to_update_dbus(cfg);
        let _ = self.command_tx.try_send(DbusCommand::UpdateConfig(map));
    }
}

impl Drop for DaemonClient {
    fn drop(&mut self) {
        let _ = self.command_tx.try_send(DbusCommand::Quit);
    }
}

enum RunOutcome {
    Quit,
    Disconnected(String),
}

async fn worker_loop(
    cmd_rx: async_channel::Receiver<DbusCommand>,
    event_tx: async_channel::Sender<ClientEvent>,
) {
    loop {
        match run_session(&cmd_rx, &event_tx).await {
            RunOutcome::Quit => break,
            RunOutcome::Disconnected(reason) => {
                let _ = event_tx.try_send(ClientEvent::Disconnected(reason));
                // 退避重连；退避期间仍可响应 Quit 立即退出。
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                    cmd = cmd_rx.recv() => {
                        if let Ok(DbusCommand::Quit) = cmd {
                            break;
                        }
                    }
                }
            }
        }
    }
}

async fn run_session(
    cmd_rx: &async_channel::Receiver<DbusCommand>,
    event_tx: &async_channel::Sender<ClientEvent>,
) -> RunOutcome {
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(error) => {
            return RunOutcome::Disconnected(format!("cannot connect to session bus: {error}"));
        }
    };
    let proxy = match Proxy::new(&conn, BUS_NAME, PATH, INTERFACE).await {
        Ok(p) => p,
        Err(error) => {
            return RunOutcome::Disconnected(format!("cannot build D-Bus proxy: {error}"));
        }
    };

    let raw_config = match fetch_config(&proxy).await {
        Ok(cfg) => cfg,
        Err(error) => return RunOutcome::Disconnected(error),
    };
    let _ = event_tx.try_send(ClientEvent::Connected);
    let _ = event_tx.try_send(ClientEvent::Config(from_dbus(&raw_config)));

    if let Ok(interfaces) = fetch_interfaces(&proxy).await {
        let _ = event_tx.try_send(ClientEvent::Interfaces(interfaces));
    }
    if let Ok(status) = fetch_collector_status(&proxy).await {
        let _ = event_tx.try_send(ClientEvent::CollectorStatus(status));
    }

    let mut changes = match proxy.receive_signal("ConfigChanged").await {
        Ok(stream) => stream,
        Err(error) => {
            return RunOutcome::Disconnected(format!("cannot subscribe ConfigChanged: {error}"));
        }
    };

    // daemon 退出时 ConfigChanged 流不会结束；空闲时没人调用方法就永远发现不了断连，
    // 界面会一直显示“已连接”。这里每 2 秒主动确认服务名是否仍被持有。
    let bus = match zbus::fdo::DBusProxy::new(&conn).await {
        Ok(bus) => bus,
        Err(error) => {
            return RunOutcome::Disconnected(format!("cannot query the session bus: {error}"));
        }
    };
    let mut health = tokio::time::interval(Duration::from_secs(2));

    loop {
        tokio::select! {
            _ = health.tick() => {
                let owned = match zbus::names::BusName::try_from(BUS_NAME) {
                    Ok(name) => bus.name_has_owner(name).await.unwrap_or(false),
                    Err(_) => false,
                };
                if !owned {
                    return RunOutcome::Disconnected("守护进程已退出".into());
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Ok(DbusCommand::Quit) => return RunOutcome::Quit,
                    Ok(DbusCommand::Refresh) => {
                        if let Ok(raw) = fetch_config(&proxy).await {
                            let _ = event_tx.try_send(ClientEvent::Config(from_dbus(&raw)));
                        } else {
                            return RunOutcome::Disconnected("GetConfig failed".into());
                        }
                        if let Ok(status) = fetch_collector_status(&proxy).await {
                            let _ = event_tx.try_send(ClientEvent::CollectorStatus(status));
                        }
                    }
                    Ok(DbusCommand::QueryTrafficOverview) => {
                        let result = fetch_traffic_overview(&proxy).await;
                        let _ = event_tx.try_send(ClientEvent::TrafficOverview(result));
                    }
                    Ok(DbusCommand::QueryTrafficRange(scope, anchor)) => {
                        let result = fetch_traffic_range(&proxy, &scope, &anchor).await;
                        let _ = event_tx.try_send(ClientEvent::TrafficRange(
                            scope, anchor, result,
                        ));
                    }
                    Ok(DbusCommand::QueryAppUsage(date)) => {
                        let result = fetch_app_usage(&proxy, &date).await;
                        let _ = event_tx
                            .try_send(ClientEvent::AppUsage(date, result));
                    }
                    Ok(DbusCommand::UpdateConfig(map)) => {
                        let result = update_config(&proxy, map).await;
                        let _ = event_tx.try_send(ClientEvent::UpdateResult(result));
                    }
                    Err(_) => return RunOutcome::Quit,
                }
            }
            signal = changes.next() => {
                match signal {
                    Some(_) => {
                        if let Ok(raw) = fetch_config(&proxy).await {
                            let _ = event_tx.try_send(ClientEvent::Config(from_dbus(&raw)));
                        } else {
                            return RunOutcome::Disconnected("GetConfig after ConfigChanged failed".into());
                        }
                        if let Ok(status) = fetch_collector_status(&proxy).await {
                            let _ = event_tx.try_send(ClientEvent::CollectorStatus(status));
                        }
                    }
                    None => return RunOutcome::Disconnected("ConfigChanged stream ended".into()),
                }
            }
        }
    }
}

async fn fetch_config(proxy: &Proxy<'_>) -> Result<HashMap<String, OwnedValue>, String> {
    let reply = proxy
        .call_method("GetConfig", &())
        .await
        .map_err(|error| format!("GetConfig failed: {error}"))?;
    reply
        .body()
        .deserialize::<HashMap<String, OwnedValue>>()
        .map_err(|error| format!("GetConfig decode: {error}"))
}

async fn fetch_interfaces(proxy: &Proxy<'_>) -> Result<Vec<String>, String> {
    proxy
        .get_property::<Vec<String>>("Interfaces")
        .await
        .map_err(|error| format!("Interfaces property: {error}"))
}

async fn fetch_collector_status(proxy: &Proxy<'_>) -> Result<HashMap<String, OwnedValue>, String> {
    proxy
        .get_property::<HashMap<String, OwnedValue>>("CollectorStatus")
        .await
        .map_err(|error| format!("CollectorStatus property: {error}"))
}

async fn fetch_traffic_overview(proxy: &Proxy<'_>) -> Result<TrafficOverviewView, String> {
    let reply = proxy
        .call_method("GetTrafficOverview", &())
        .await
        .map_err(|error| format!("GetTrafficOverview failed: {error}"))?;
    let raw = reply
        .body()
        .deserialize::<HashMap<String, OwnedValue>>()
        .map_err(|error| format!("GetTrafficOverview decode: {error}"))?;
    parse_traffic_overview(&raw)
}

async fn fetch_traffic_range(
    proxy: &Proxy<'_>,
    scope: &str,
    anchor: &str,
) -> Result<TrafficRangeView, String> {
    let reply = proxy
        .call_method("GetTrafficRange", &(scope, anchor))
        .await
        .map_err(|error| format!("GetTrafficRange failed: {error}"))?;
    let raw = reply
        .body()
        .deserialize::<HashMap<String, OwnedValue>>()
        .map_err(|error| format!("GetTrafficRange decode: {error}"))?;
    parse_traffic_range(&raw)
}

async fn fetch_app_usage(proxy: &Proxy<'_>, date: &str) -> Result<AppUsageView, String> {
    let reply = proxy
        .call_method("GetAppUsage", &(date))
        .await
        .map_err(|error| format!("GetAppUsage failed: {error}"))?;
    let raw = reply
        .body()
        .deserialize::<HashMap<String, OwnedValue>>()
        .map_err(|error| format!("GetAppUsage decode: {error}"))?;
    parse_app_usage(&raw)
}

fn parse_app_usage(raw: &HashMap<String, OwnedValue>) -> Result<AppUsageView, String> {
    let entries = Vec::<OwnedValue>::try_from(clone_field(raw, "apps")?)
        .map_err(|error| format!("app usage reply 'apps': {error}"))?;
    let mut apps = Vec::with_capacity(entries.len());
    for entry in entries {
        let map = HashMap::<String, OwnedValue>::try_from(entry)
            .map_err(|error| format!("app usage row: {error}"))?;
        apps.push(AppUsageRowView {
            id: field_string(&map, "id")?,
            name: field_string(&map, "name")?,
            rx: field_u64(&map, "rx")?,
            tx: field_u64(&map, "tx")?,
        });
    }
    Ok(AppUsageView {
        date: field_string(raw, "date")?,
        status: field_string(raw, "status")?,
        reason: field_string(raw, "reason")?,
        apps,
        total_rx: field_u64(raw, "total_rx")?,
        total_tx: field_u64(raw, "total_tx")?,
        attributed_rx: field_u64(raw, "attributed_rx")?,
        attributed_tx: field_u64(raw, "attributed_tx")?,
        unattributed_rx: field_u64(raw, "unattributed_rx")?,
        unattributed_tx: field_u64(raw, "unattributed_tx")?,
    })
}

fn clone_field(map: &HashMap<String, OwnedValue>, key: &str) -> Result<OwnedValue, String> {
    map.get(key)
        .ok_or_else(|| format!("history reply missing '{key}'"))?
        .try_clone()
        .map_err(|error| format!("history reply '{key}': {error}"))
}

fn field_string(map: &HashMap<String, OwnedValue>, key: &str) -> Result<String, String> {
    String::try_from(clone_field(map, key)?)
        .map_err(|error| format!("history reply '{key}': {error}"))
}

fn field_u64(map: &HashMap<String, OwnedValue>, key: &str) -> Result<u64, String> {
    u64::try_from(clone_field(map, key)?).map_err(|error| format!("history reply '{key}': {error}"))
}

fn parse_period_total(value: OwnedValue) -> Result<PeriodTotalView, String> {
    let map = HashMap::<String, OwnedValue>::try_from(value)
        .map_err(|error| format!("history period: {error}"))?;
    Ok(PeriodTotalView {
        start: field_string(&map, "start")?,
        end: field_string(&map, "end")?,
        rx: field_u64(&map, "rx")?,
        tx: field_u64(&map, "tx")?,
    })
}

fn parse_traffic_overview(
    raw: &HashMap<String, OwnedValue>,
) -> Result<TrafficOverviewView, String> {
    Ok(TrafficOverviewView {
        today: parse_period_total(clone_field(raw, "today")?)?,
        week: parse_period_total(clone_field(raw, "week")?)?,
        month: parse_period_total(clone_field(raw, "month")?)?,
    })
}

fn parse_interfaces(value: OwnedValue) -> Result<Vec<InterfaceTrafficView>, String> {
    let entries = Vec::<OwnedValue>::try_from(value)
        .map_err(|error| format!("history reply 'interfaces': {error}"))?;
    let mut interfaces = Vec::with_capacity(entries.len());
    for entry in entries {
        let map = HashMap::<String, OwnedValue>::try_from(entry)
            .map_err(|error| format!("history interface: {error}"))?;
        interfaces.push(InterfaceTrafficView {
            name: field_string(&map, "name")?,
            rx: field_u64(&map, "rx")?,
            tx: field_u64(&map, "tx")?,
        });
    }
    Ok(interfaces)
}

fn parse_daily_days(value: OwnedValue) -> Result<Vec<DailyTrafficDayView>, String> {
    let entries = Vec::<OwnedValue>::try_from(value)
        .map_err(|error| format!("history reply 'days': {error}"))?;
    let mut days = Vec::with_capacity(entries.len());
    for entry in entries {
        let map = HashMap::<String, OwnedValue>::try_from(entry)
            .map_err(|error| format!("history day: {error}"))?;
        days.push(DailyTrafficDayView {
            date: field_string(&map, "date")?,
            rx: field_u64(&map, "rx")?,
            tx: field_u64(&map, "tx")?,
        });
    }
    Ok(days)
}

fn parse_traffic_range(raw: &HashMap<String, OwnedValue>) -> Result<TrafficRangeView, String> {
    Ok(TrafficRangeView {
        scope: field_string(raw, "scope")?,
        start: field_string(raw, "start")?,
        end: field_string(raw, "end")?,
        rx: field_u64(raw, "rx")?,
        tx: field_u64(raw, "tx")?,
        days: parse_daily_days(clone_field(raw, "days")?)?,
        interfaces: parse_interfaces(clone_field(raw, "interfaces")?)?,
    })
}

async fn update_config(proxy: &Proxy<'_>, map: HashMap<String, OwnedValue>) -> Result<(), String> {
    proxy
        .call_method("UpdateConfig", &(map,))
        .await
        .map_err(|error| format!("UpdateConfig failed: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        parse_app_usage, parse_traffic_overview, parse_traffic_range, DailyTrafficDayView,
        InterfaceTrafficView, PeriodTotalView, TrafficOverviewView, TrafficRangeView,
    };
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedValue, Value};

    fn owned(value: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(value).expect("constructed D-Bus values are owned")
    }

    fn period(start: &str, end: &str, rx: u64, tx: u64) -> Value<'static> {
        let mut map: HashMap<String, Value<'static>> = HashMap::new();
        map.insert("start".into(), Value::from(start.to_string()));
        map.insert("end".into(), Value::from(end.to_string()));
        map.insert("rx".into(), Value::from(rx));
        map.insert("tx".into(), Value::from(tx));
        Value::from(map)
    }

    fn app_usage_message() -> HashMap<String, OwnedValue> {
        let mut row: HashMap<String, Value<'static>> = HashMap::new();
        row.insert("id".into(), Value::from("wechat".to_string()));
        row.insert("name".into(), Value::from("微信".to_string()));
        row.insert("rx".into(), Value::from(500u64));
        row.insert("tx".into(), Value::from(20u64));
        let mut raw: HashMap<String, OwnedValue> = HashMap::new();
        raw.insert("date".into(), owned(Value::from("2026-12-13".to_string())));
        raw.insert("status".into(), owned(Value::from("ok".to_string())));
        raw.insert("reason".into(), owned(Value::from(String::new())));
        raw.insert("apps".into(), owned(Value::from(vec![Value::from(row)])));
        raw.insert("total_rx".into(), owned(Value::from(1_200u64)));
        raw.insert("total_tx".into(), owned(Value::from(300u64)));
        raw.insert("attributed_rx".into(), owned(Value::from(500u64)));
        raw.insert("attributed_tx".into(), owned(Value::from(20u64)));
        raw.insert("unattributed_rx".into(), owned(Value::from(700u64)));
        raw.insert("unattributed_tx".into(), owned(Value::from(280u64)));
        raw
    }

    #[test]
    fn app_usage_parses_rows_and_totals() {
        let view = parse_app_usage(&app_usage_message()).unwrap();
        assert_eq!(view.date, "2026-12-13");
        assert_eq!(view.status, "ok");
        assert_eq!(view.apps.len(), 1);
        assert_eq!(view.apps[0].name, "微信");
        assert_eq!((view.total_rx, view.total_tx), (1_200, 300));
        assert_eq!((view.unattributed_rx, view.unattributed_tx), (700, 280));

        let mut missing = app_usage_message();
        missing.remove("total_tx");
        assert!(parse_app_usage(&missing).unwrap_err().contains("total_tx"));
    }

    #[test]
    fn overview_parses_three_periods() {
        let mut raw = HashMap::new();
        raw.insert(
            "today".into(),
            owned(period("2026-11-29", "2026-11-29", 10, 20)),
        );
        raw.insert(
            "week".into(),
            owned(period("2026-11-23", "2026-11-29", 100, 200)),
        );
        raw.insert(
            "month".into(),
            owned(period("2026-11-01", "2026-11-30", 1000, 2000)),
        );
        assert_eq!(
            parse_traffic_overview(&raw).unwrap(),
            TrafficOverviewView {
                today: PeriodTotalView {
                    start: "2026-11-29".into(),
                    end: "2026-11-29".into(),
                    rx: 10,
                    tx: 20,
                },
                week: PeriodTotalView {
                    start: "2026-11-23".into(),
                    end: "2026-11-29".into(),
                    rx: 100,
                    tx: 200,
                },
                month: PeriodTotalView {
                    start: "2026-11-01".into(),
                    end: "2026-11-30".into(),
                    rx: 1000,
                    tx: 2000,
                },
            }
        );
    }

    fn range_message() -> HashMap<String, OwnedValue> {
        let mut day: HashMap<String, Value<'static>> = HashMap::new();
        day.insert("date".into(), Value::from("2026-11-29"));
        day.insert("rx".into(), Value::from(64_u64));
        day.insert("tx".into(), Value::from(32_u64));

        let mut interface: HashMap<String, Value<'static>> = HashMap::new();
        interface.insert("stable".into(), Value::from("mac:001122334455"));
        interface.insert("name".into(), Value::from("enp0s3"));
        interface.insert("rx".into(), Value::from(64_u64));
        interface.insert("tx".into(), Value::from(32_u64));

        let mut raw = HashMap::new();
        raw.insert("scope".into(), owned(Value::from("week")));
        raw.insert("start".into(), owned(Value::from("2026-11-23")));
        raw.insert("end".into(), owned(Value::from("2026-11-29")));
        raw.insert("rx".into(), owned(Value::from(64_u64)));
        raw.insert("tx".into(), owned(Value::from(32_u64)));
        raw.insert("days".into(), owned(Value::from(vec![Value::from(day)])));
        raw.insert(
            "interfaces".into(),
            owned(Value::from(vec![Value::from(interface)])),
        );
        raw
    }

    #[test]
    fn range_parses_days_and_interfaces() {
        assert_eq!(
            parse_traffic_range(&range_message()).unwrap(),
            TrafficRangeView {
                scope: "week".into(),
                start: "2026-11-23".into(),
                end: "2026-11-29".into(),
                rx: 64,
                tx: 32,
                days: vec![DailyTrafficDayView {
                    date: "2026-11-29".into(),
                    rx: 64,
                    tx: 32,
                }],
                interfaces: vec![InterfaceTrafficView {
                    name: "enp0s3".into(),
                    rx: 64,
                    tx: 32,
                }],
            }
        );
    }

    #[test]
    fn range_accepts_empty_day_and_interface_lists() {
        let mut raw = range_message();
        raw.insert(
            "days".into(),
            owned(Value::from(Vec::<Value<'static>>::new())),
        );
        raw.insert(
            "interfaces".into(),
            owned(Value::from(Vec::<Value<'static>>::new())),
        );
        let range = parse_traffic_range(&raw).unwrap();
        assert!(range.days.is_empty());
        assert!(range.interfaces.is_empty());
    }

    #[test]
    fn range_rejects_missing_required_field() {
        let mut raw = range_message();
        raw.remove("rx");
        let error = parse_traffic_range(&raw).expect_err("missing rx must fail");
        assert!(error.contains("rx"), "unexpected error: {error}");
    }
}
