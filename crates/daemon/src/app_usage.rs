//! 每日应用流量：把 helper 的累计计数器换算成增量，按应用归并并缓存当日数据。
//!
//! 计数器换算与应用归并是纯函数，可用构造的进程行测试；`AppUsage` 只负责保存
//! 当日尚未落盘的增量，由调度器每帧喂入、每分钟落盘一次。

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::history::AppDayRow;
use zbus::zvariant::{OwnedValue, Value};

/// 当日增量落盘间隔；异常退出最多丢失这段时间的应用数据。
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(60);

/// helper `GetProcessCounters` 的一行：一个「进程 × 网卡」的累计计数器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessCounter {
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    /// 可执行文件路径；helper 读不到时为空字符串。
    pub exe: String,
    pub uid: u32,
    pub ifindex: u32,
    pub rx_total: u64,
    pub tx_total: u64,
}

/// 应用标识：可执行文件名；读不到可执行文件时退回进程名。
///
/// 同一可执行文件的多个子进程（浏览器、Electron 应用）因此合并成一条。
pub fn app_id(exe: &str, name: &str) -> String {
    Path::new(exe)
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or(name)
        .to_owned()
}

/// 解析 `GetProcessCounters` 的 `counters` 数组。
pub fn parse_counters(dict: &HashMap<String, OwnedValue>) -> Result<Vec<ProcessCounter>, String> {
    let value = dict
        .get("counters")
        .ok_or_else(|| "GetProcessCounters is missing 'counters'".to_string())?;
    let rows = Vec::<OwnedValue>::try_from(
        value
            .try_clone()
            .map_err(|error| format!("GetProcessCounters.counters: {error}"))?,
    )
    .map_err(|error| format!("GetProcessCounters.counters: expected av: {error}"))?;
    let mut counters = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        let path = format!("counters[{index}]");
        let row: HashMap<String, OwnedValue> = row
            .try_into()
            .map_err(|error| format!("{path}: expected a{{sv}}: {error}"))?;
        let text = |key: &str| {
            String::try_from(field(&row, key, &path)?)
                .map_err(|error| format!("{path}.{key}: {error}"))
        };
        // helper 的整数列宽不一（u32 / u64），按任意整数类型读取。
        let number = |key: &str| integer(field(&row, key, &path)?, &format!("{path}.{key}"));
        let narrow = |key: &str| {
            u32::try_from(number(key)?).map_err(|_| format!("{path}.{key} is too large"))
        };
        let pid = narrow("pid")?;
        if pid == 0 {
            return Err(format!("{path}.pid must not be zero"));
        }
        counters.push(ProcessCounter {
            pid,
            start_time: number("start_time")?,
            name: text("name")?,
            exe: text("exe")?,
            uid: narrow("uid")?,
            ifindex: narrow("ifindex")?,
            rx_total: number("rx_total")?,
            tx_total: number("tx_total")?,
        });
    }
    Ok(counters)
}

/// 把任意宽度的无符号整数总线值读成 `u64`。
fn integer(value: OwnedValue, context: &str) -> Result<u64, String> {
    match Value::from(value) {
        Value::U8(value) => Ok(u64::from(value)),
        Value::U16(value) => Ok(u64::from(value)),
        Value::U32(value) => Ok(u64::from(value)),
        Value::U64(value) => Ok(value),
        other => Err(format!(
            "{context}: expected an unsigned integer, got {}",
            other.value_signature()
        )),
    }
}

fn field(
    dict: &HashMap<String, OwnedValue>,
    key: &str,
    context: &str,
) -> Result<OwnedValue, String> {
    dict.get(key)
        .ok_or_else(|| format!("{context} is missing '{key}'"))?
        .try_clone()
        .map_err(|error| format!("{context}.{key}: {error}"))
}

/// 把累计计数器换算成本次增量；只保留指定网卡的行。
///
/// - 第一次看到某个进程只建立基线，不计数（累计值包含守护进程启动前的流量）。
/// - 本次小于上次（helper 重启）时，把本次的值整体计入。
/// - 同一应用标识的进程合并。
#[derive(Debug, Default)]
pub struct Accumulator {
    previous: HashMap<(u32, u64, u32), (u64, u64)>,
}

impl Accumulator {
    pub fn observe(
        &mut self,
        rows: &[ProcessCounter],
        ifindex: Option<u32>,
    ) -> BTreeMap<String, (String, u64, u64)> {
        let mut seen = HashMap::with_capacity(rows.len());
        let mut deltas: BTreeMap<String, (String, u64, u64)> = BTreeMap::new();
        for row in rows {
            if ifindex.is_some_and(|active| active != row.ifindex) {
                continue;
            }
            let key = (row.pid, row.start_time, row.ifindex);
            let (rx, tx) = match self.previous.get(&key) {
                Some(&(previous_rx, previous_tx))
                    if row.rx_total >= previous_rx && row.tx_total >= previous_tx =>
                {
                    (row.rx_total - previous_rx, row.tx_total - previous_tx)
                }
                Some(_) => (row.rx_total, row.tx_total),
                None => (0, 0),
            };
            seen.insert(key, (row.rx_total, row.tx_total));
            if rx == 0 && tx == 0 {
                continue;
            }
            let id = app_id(&row.exe, &row.name);
            let entry = deltas.entry(id).or_insert((row.name.clone(), 0, 0));
            entry.1 = entry.1.saturating_add(rx);
            entry.2 = entry.2.saturating_add(tx);
        }
        self.previous = seen;
        deltas
    }
}

/// 当日尚未落盘的应用增量。
#[derive(Debug, Default)]
struct DayTable {
    ymd: String,
    apps: BTreeMap<String, AppDayRow>,
}

impl DayTable {
    fn add(&mut self, ymd: &str, deltas: BTreeMap<String, (String, u64, u64)>) {
        if self.ymd != ymd {
            self.ymd = ymd.to_owned();
            self.apps.clear();
        }
        for (app, (name, rx, tx)) in deltas {
            let entry = self.apps.entry(app.clone()).or_insert(AppDayRow {
                app,
                name: String::new(),
                rx: 0,
                tx: 0,
            });
            entry.name.clone_from(&name);
            entry.rx = entry.rx.saturating_add(rx);
            entry.tx = entry.tx.saturating_add(tx);
        }
    }
}

/// 某天应用排行的完整结果；`GetAppUsage` 的数据来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUsageReport {
    pub date: String,
    /// `ok` | `no_data` | `disabled` | `unavailable`
    pub status: &'static str,
    /// 非 `ok` 状态下的说明；正常时为空。
    pub reason: String,
    /// 按上下行之和降序，名称已解析。
    pub apps: Vec<AppDayRow>,
    /// 当日网卡下行/上行总量，与历史页口径一致。
    pub total_rx: u64,
    pub total_tx: u64,
    /// 已归到具体应用的流量。
    pub attributed_rx: u64,
    pub attributed_tx: u64,
    /// 总量减去已归属部分，最小为 0。
    pub unattributed_rx: u64,
    pub unattributed_tx: u64,
}

impl AppUsageReport {
    /// 没有数据可返回时的报告（功能未开启或 helper 不可用）。
    pub fn status_only(date: &str, status: &'static str) -> Self {
        Self {
            date: date.to_owned(),
            status,
            reason: String::new(),
            apps: Vec::new(),
            total_rx: 0,
            total_tx: 0,
            attributed_rx: 0,
            attributed_tx: 0,
            unattributed_rx: 0,
            unattributed_tx: 0,
        }
    }

    pub fn with_reason(mut self, reason: String) -> Self {
        self.reason = reason;
        self
    }

    /// 合并数据库中的行与尚未落盘的当日增量，并计算已归属/未归属流量。
    pub fn build(
        date: &str,
        total: (u64, u64),
        mut rows: Vec<AppDayRow>,
        pending: Vec<AppDayRow>,
    ) -> Self {
        for row in pending {
            match rows.iter_mut().find(|existing| existing.app == row.app) {
                Some(existing) => {
                    existing.rx = existing.rx.saturating_add(row.rx);
                    existing.tx = existing.tx.saturating_add(row.tx);
                }
                None => rows.push(row),
            }
        }
        rows.sort_by(|left, right| {
            (right.rx + right.tx)
                .cmp(&(left.rx + left.tx))
                .then_with(|| left.app.cmp(&right.app))
        });
        let sum = |select: fn(&AppDayRow) -> u64| {
            rows.iter()
                .fold(0u64, |acc, row| acc.saturating_add(select(row)))
        };
        let attributed_rx = sum(|row| row.rx);
        let attributed_tx = sum(|row| row.tx);
        Self {
            date: date.to_owned(),
            status: if rows.is_empty() { "no_data" } else { "ok" },
            reason: String::new(),
            apps: rows,
            total_rx: total.0,
            total_tx: total.1,
            attributed_rx,
            attributed_tx,
            unattributed_rx: total.0.saturating_sub(attributed_rx),
            unattributed_tx: total.1.saturating_sub(attributed_tx),
        }
    }
}

/// 应用统计的可用性；供 D-Bus 与设置界面区分「未开启」「helper 不可用」「正常」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageStatus {
    Disabled,
    Unavailable(String),
    Ready,
}

struct Inner {
    enabled: bool,
    helper_error: Option<String>,
    table: Option<DayTable>,
    last_flush: Instant,
}

/// 守护进程内的当日应用流量状态；调度器写入，D-Bus 读取。
pub struct AppUsage {
    accumulator: Mutex<Accumulator>,
    inner: Mutex<Inner>,
}

impl AppUsage {
    pub fn new(enabled: bool, now: Instant) -> Self {
        Self {
            accumulator: Mutex::new(Accumulator::default()),
            inner: Mutex::new(Inner {
                enabled,
                helper_error: None,
                table: None,
                last_flush: now,
            }),
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.enabled = enabled;
        }
    }

    /// 记录最近一次 helper 查询的结果；`None` 表示查询成功。
    pub fn note_helper(&self, error: Option<String>) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.helper_error = error;
        }
    }

    pub fn status(&self) -> UsageStatus {
        match self.inner.lock() {
            Ok(inner) => match (inner.enabled, &inner.helper_error) {
                (false, _) => UsageStatus::Disabled,
                (true, Some(reason)) => UsageStatus::Unavailable(reason.clone()),
                (true, None) => UsageStatus::Ready,
            },
            Err(_) => UsageStatus::Unavailable("app usage state is unavailable".into()),
        }
    }

    /// 把一批计数器换算成增量并入当日表；功能关闭时不累计。
    pub fn add(&self, rows: &[ProcessCounter], ifindex: Option<u32>, ymd: &str) {
        let deltas = match self.accumulator.lock() {
            Ok(mut accumulator) => accumulator.observe(rows, ifindex),
            Err(_) => return,
        };
        if deltas.is_empty() {
            return;
        }
        if let Ok(mut inner) = self.inner.lock() {
            if inner.enabled {
                inner
                    .table
                    .get_or_insert_with(DayTable::default)
                    .add(ymd, deltas);
            }
        }
    }

    /// 取出到期或跨天的当日数据；返回 `(日期, 行)`，无需落盘时为 `None`。
    pub fn take_due(
        &self,
        now: Instant,
        ymd: &str,
        force: bool,
    ) -> Option<(String, Vec<AppDayRow>)> {
        let mut inner = self.inner.lock().ok()?;
        let table = inner.table.as_ref()?;
        let expired = now.saturating_duration_since(inner.last_flush) >= FLUSH_INTERVAL;
        if !force && !expired && table.ymd == ymd {
            return None;
        }
        let taken = inner.table.take()?;
        inner.table = Some(DayTable {
            ymd: ymd.to_owned(),
            apps: BTreeMap::new(),
        });
        inner.last_flush = now;
        if taken.apps.is_empty() {
            return None;
        }
        Some((taken.ymd, taken.apps.into_values().collect()))
    }

    /// 某天尚未落盘的增量，供查询当日数据时与数据库合并。
    pub fn pending(&self, ymd: &str) -> Vec<AppDayRow> {
        match self.inner.lock() {
            Ok(inner) => inner
                .table
                .as_ref()
                .filter(|table| table.ymd == ymd)
                .map(|table| table.apps.values().cloned().collect())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn counter(pid: u32, exe: &str, name: &str, ifindex: u32, rx: u64, tx: u64) -> ProcessCounter {
        ProcessCounter {
            pid,
            start_time: 100,
            name: name.into(),
            exe: exe.into(),
            uid: 1000,
            ifindex,
            rx_total: rx,
            tx_total: tx,
        }
    }

    #[test]
    fn app_id_uses_the_executable_name_and_falls_back_to_the_process_name() {
        assert_eq!(app_id("/opt/wechat/wechat", "wechat"), "wechat");
        assert_eq!(app_id("/usr/lib/firefox/firefox", "firefox"), "firefox");
        assert_eq!(app_id("", "Web Content"), "Web Content");
    }

    #[test]
    fn first_observation_only_sets_the_baseline() {
        let mut accumulator = Accumulator::default();
        let rows = [counter(1, "/opt/wechat/wechat", "wechat", 2, 5_000, 1_000)];
        assert!(accumulator.observe(&rows, Some(2)).is_empty());
    }

    #[test]
    fn deltas_are_filtered_by_interface_and_merged_per_app() {
        let mut accumulator = Accumulator::default();
        let first = [
            counter(1, "/opt/wechat/wechat", "wechat", 2, 1_000, 500),
            counter(2, "/opt/wechat/wechat", "wechat", 2, 2_000, 100),
            counter(3, "/usr/bin/vpn", "vpn", 9, 9_000, 9_000),
        ];
        assert!(accumulator.observe(&first, Some(2)).is_empty());
        let second = [
            counter(1, "/opt/wechat/wechat", "wechat", 2, 1_600, 500),
            counter(2, "/opt/wechat/wechat", "wechat", 2, 2_050, 300),
            counter(3, "/usr/bin/vpn", "vpn", 9, 99_000, 99_000),
        ];
        let deltas = accumulator.observe(&second, Some(2));
        assert_eq!(deltas.len(), 1, "other interfaces are ignored");
        assert_eq!(deltas["wechat"], ("wechat".to_owned(), 650, 200));
    }

    #[test]
    fn counter_rollback_counts_the_new_value_and_pid_reuse_resets() {
        let mut accumulator = Accumulator::default();
        accumulator.observe(&[counter(7, "/bin/app", "app", 2, 800, 800)], Some(2));
        let deltas = accumulator.observe(&[counter(7, "/bin/app", "app", 2, 30, 30)], Some(2));
        assert_eq!(deltas["app"].1, 30, "helper restart counts the new value");

        // 同一 PID 换了启动时间：视为新进程，只建立基线。
        let mut reused = counter(7, "/bin/app", "app", 2, 400, 400);
        reused.start_time = 200;
        assert!(accumulator.observe(&[reused.clone()], Some(2)).is_empty());
        reused.rx_total = 450;
        let deltas = accumulator.observe(&[reused], Some(2));
        assert_eq!(deltas["app"].1, 50);
    }

    #[test]
    fn counters_are_parsed_from_the_helper_reply() {
        let mut row: HashMap<String, Value<'static>> = HashMap::new();
        row.insert("pid".into(), Value::from(42u32));
        row.insert("start_time".into(), Value::from(1234u64));
        row.insert("name".into(), Value::from("demo".to_owned()));
        row.insert("exe".into(), Value::from("/opt/demo/demo".to_owned()));
        row.insert("uid".into(), Value::from(1000u32));
        row.insert("ifindex".into(), Value::from(2u32));
        row.insert("rx_total".into(), Value::from(10u64));
        row.insert("tx_total".into(), Value::from(20u64));
        let mut dict = HashMap::new();
        dict.insert(
            "counters".into(),
            OwnedValue::try_from(Value::from(vec![Value::from(row)])).unwrap(),
        );
        let rows = parse_counters(&dict).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].exe, "/opt/demo/demo");
        assert_eq!((rows[0].rx_total, rows[0].tx_total), (10, 20));

        let mut empty = HashMap::new();
        empty.insert(
            "counters".into(),
            OwnedValue::try_from(Value::from(Vec::<Value<'static>>::new())).unwrap(),
        );
        assert!(parse_counters(&empty).unwrap().is_empty());
        assert!(parse_counters(&HashMap::new())
            .unwrap_err()
            .contains("missing 'counters'"));
    }

    #[test]
    fn day_table_flushes_on_interval_day_change_and_shutdown() {
        let now = Instant::now();
        let usage = AppUsage::new(true, now);
        assert_eq!(usage.status(), UsageStatus::Ready);

        // 第一次只建立基线，当日表保持为空。
        usage.add(
            &[counter(1, "/opt/wechat/wechat", "wechat", 2, 100, 10)],
            Some(2),
            "2026-12-13",
        );
        usage.add(
            &[counter(1, "/opt/wechat/wechat", "wechat", 2, 160, 15)],
            Some(2),
            "2026-12-13",
        );
        assert_eq!(usage.pending("2026-12-13")[0].rx, 60);
        assert!(usage
            .take_due(now + Duration::from_secs(30), "2026-12-13", false)
            .is_none());

        // 到期落盘后当日表清空。
        let (ymd, rows) = usage
            .take_due(now + Duration::from_secs(61), "2026-12-13", false)
            .unwrap();
        assert_eq!(ymd, "2026-12-13");
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].rx, rows[0].tx), (60, 5));
        assert!(usage.pending("2026-12-13").is_empty());

        // 跨天：旧日期的数据按旧日期落盘。
        usage.add(
            &[counter(1, "/opt/wechat/wechat", "wechat", 2, 200, 15)],
            Some(2),
            "2026-12-13",
        );
        let (ymd, _) = usage
            .take_due(now + Duration::from_secs(62), "2026-12-14", false)
            .unwrap();
        assert_eq!(ymd, "2026-12-13");

        // 关闭功能后不再累计，状态变为「未开启」。
        usage.set_enabled(false);
        assert_eq!(usage.status(), UsageStatus::Disabled);
        usage.add(
            &[counter(1, "/opt/wechat/wechat", "wechat", 2, 300, 15)],
            Some(2),
            "2026-12-14",
        );
        assert!(usage.pending("2026-12-14").is_empty());
    }

    #[test]
    fn report_merges_pending_rows_sorts_and_splits_unattributed() {
        let row = |app: &str, rx: u64, tx: u64| AppDayRow {
            app: app.into(),
            name: app.into(),
            rx,
            tx,
        };
        let report = AppUsageReport::build(
            "2026-12-13",
            (1_000, 500),
            vec![row("browser", 300, 100), row("wechat", 100, 50)],
            vec![row("wechat", 20, 5), row("music", 10, 0)],
        );
        assert_eq!(report.status, "ok");
        let order: Vec<&str> = report.apps.iter().map(|row| row.app.as_str()).collect();
        assert_eq!(order, ["browser", "wechat", "music"]);
        assert_eq!((report.attributed_rx, report.attributed_tx), (430, 155));
        assert_eq!((report.unattributed_rx, report.unattributed_tx), (570, 345));

        let empty = AppUsageReport::build("2026-12-13", (10, 10), vec![], vec![]);
        assert_eq!(empty.status, "no_data");
        assert_eq!((empty.unattributed_rx, empty.unattributed_tx), (10, 10));

        // 已归属流量超过总量（例如统计了另一张网卡）时不显示负数。
        let overflow = AppUsageReport::build("2026-12-13", (5, 5), vec![row("a", 9, 9)], vec![]);
        assert_eq!((overflow.unattributed_rx, overflow.unattributed_tx), (0, 0));
    }

    #[test]
    fn helper_failure_is_reported_until_the_next_successful_query() {
        let usage = AppUsage::new(true, Instant::now());
        usage.note_helper(Some("helper is not running".into()));
        assert_eq!(
            usage.status(),
            UsageStatus::Unavailable("helper is not running".into())
        );
        usage.note_helper(None);
        assert_eq!(usage.status(), UsageStatus::Ready);
    }
}
