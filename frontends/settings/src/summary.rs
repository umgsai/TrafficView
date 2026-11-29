//! 历史汇总的纯展示逻辑：日期补齐、周分组、月历空格与条形缩放。
//!
//! 这里不依赖 GTK，便于对跨月周、闰年和空数据做单元测试。

use chrono::{Datelike, NaiveDate};

use crate::dbus::DailyTrafficDayView;

/// 明细粒度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryScope {
    Day,
    Week,
    Month,
}

impl SummaryScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

/// 零填充后的单日数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayCell {
    pub date: NaiveDate,
    pub rx: u64,
    pub tx: u64,
}

/// 月历：前导空格数量 + 当月每天。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarMonth {
    pub leading_blanks: u32,
    pub days: Vec<DayCell>,
}

/// 按周分组的合计；`start`/`end` 已裁剪到月内。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekBucket {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub rx: u64,
    pub tx: u64,
}

impl WeekBucket {
    pub fn iso_week(&self) -> u32 {
        self.start.iso_week().week()
    }
}

/// 严格解析 `YYYY-MM-DD`；chrono 允许非补零月份，这里额外限制形状。
pub fn parse_date(value: &str) -> Option<NaiveDate> {
    let bytes = value.as_bytes();
    let shaped = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit());
    if !shaped {
        return None;
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

/// 该日期所在月份的首日。
pub fn month_first(date: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(date.year(), date.month(), 1).unwrap_or(date)
}

/// 月份加减；`delta` 为负表示向前。
pub fn shift_month(first: NaiveDate, delta: i32) -> NaiveDate {
    let total = first.year() * 12 + (first.month0() as i32) + delta;
    let year = total.div_euclid(12);
    let month = total.rem_euclid(12) as u32 + 1;
    NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(first)
}

/// 月份最后一天。
pub fn month_last(first: NaiveDate) -> NaiveDate {
    shift_month(first, 1).pred_opt().unwrap_or(first)
}

/// 把服务端稀疏的日数据补齐成闭区间内的连续日期。
pub fn fill_days(start: NaiveDate, end: NaiveDate, days: &[DailyTrafficDayView]) -> Vec<DayCell> {
    let mut cells = Vec::new();
    let mut cursor = start;
    while cursor <= end {
        let key = cursor.format("%Y-%m-%d").to_string();
        let (rx, tx) = days
            .iter()
            .find(|day| day.date == key)
            .map(|day| (day.rx, day.tx))
            .unwrap_or((0, 0));
        cells.push(DayCell {
            date: cursor,
            rx,
            tx,
        });
        let Some(next) = cursor.succ_opt() else {
            break;
        };
        cursor = next;
    }
    cells
}

/// 月历格：周一为一周首日，返回需要跳过的空格。
pub fn calendar_month(first: NaiveDate, days: &[DayCell]) -> CalendarMonth {
    CalendarMonth {
        leading_blanks: first.weekday().num_days_from_monday(),
        days: days.to_vec(),
    }
}

/// 把整月按「周一至周日」切成若干周，首尾周裁剪到月内。
pub fn month_weeks(first: NaiveDate, days: &[DayCell]) -> Vec<WeekBucket> {
    let last = month_last(first);
    let mut buckets = Vec::new();
    let mut cursor = first;
    while cursor <= last {
        let week_start =
            cursor - chrono::Duration::days(i64::from(cursor.weekday().num_days_from_monday()));
        let week_end = week_start + chrono::Duration::days(6);
        let start = week_start.max(first);
        let end = week_end.min(last);
        let (rx, tx) = days
            .iter()
            .filter(|day| day.date >= start && day.date <= end)
            .fold((0u64, 0u64), |(rx, tx), day| {
                (rx.saturating_add(day.rx), tx.saturating_add(day.tx))
            });
        buckets.push(WeekBucket { start, end, rx, tx });
        let Some(next) = end.succ_opt() else {
            break;
        };
        cursor = next;
    }
    buckets
}

/// 条形长度比例；最大值为 0 时不除零。
pub fn bar_fraction(value: u64, max: u64) -> f64 {
    if max == 0 {
        return 0.0;
    }
    (value as f64 / max as f64).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(date: &str, rx: u64, tx: u64) -> DailyTrafficDayView {
        DailyTrafficDayView {
            date: date.into(),
            rx,
            tx,
        }
    }

    #[test]
    fn fill_days_zero_fills_missing_dates() {
        let start = parse_date("2026-11-28").unwrap();
        let end = parse_date("2026-11-30").unwrap();
        let cells = fill_days(start, end, &[day("2026-11-29", 10, 20)]);
        assert_eq!(cells.len(), 3);
        assert_eq!((cells[0].rx, cells[0].tx), (0, 0));
        assert_eq!((cells[1].rx, cells[1].tx), (10, 20));
        assert_eq!((cells[2].rx, cells[2].tx), (0, 0));
    }

    #[test]
    fn calendar_blanks_follow_the_weekday_of_the_first_day() {
        let first = parse_date("2026-11-01").unwrap();
        let calendar = calendar_month(first, &fill_days(first, month_last(first), &[]));
        // 2026-11-01 是周日，周一起始需要跳过 6 格。
        assert_eq!(calendar.leading_blanks, 6);
        assert_eq!(calendar.days.len(), 30);
    }

    #[test]
    fn month_weeks_cover_every_day_exactly_once() {
        let first = parse_date("2026-11-01").unwrap();
        let cells = fill_days(first, month_last(first), &[day("2026-11-03", 5, 7)]);
        let weeks = month_weeks(first, &cells);
        assert_eq!(weeks.first().unwrap().start, first);
        assert_eq!(weeks.last().unwrap().end, month_last(first));
        let total_days: i64 = weeks
            .iter()
            .map(|week| (week.end - week.start).num_days() + 1)
            .sum();
        assert_eq!(total_days, 30);
        let rx: u64 = weeks.iter().map(|week| week.rx).sum();
        assert_eq!(rx, 5);
    }

    #[test]
    fn month_weeks_handle_leap_february() {
        let first = parse_date("2028-02-01").unwrap();
        let cells = fill_days(first, month_last(first), &[]);
        let weeks = month_weeks(first, &cells);
        assert_eq!(cells.len(), 29);
        let total_days: i64 = weeks
            .iter()
            .map(|week| (week.end - week.start).num_days() + 1)
            .sum();
        assert_eq!(total_days, 29);
    }

    #[test]
    fn month_navigation_crosses_year_boundaries() {
        let first = parse_date("2026-12-01").unwrap();
        let next = shift_month(first, 1);
        assert_eq!(next, parse_date("2027-01-01").unwrap());
        let previous = shift_month(parse_date("2026-01-01").unwrap(), -1);
        assert_eq!(previous, parse_date("2025-12-01").unwrap());
    }

    #[test]
    fn bar_fraction_guards_zero_max() {
        assert_eq!(bar_fraction(10, 0), 0.0);
        assert_eq!(bar_fraction(5, 10), 0.5);
        assert_eq!(bar_fraction(20, 10), 1.0);
    }

    #[test]
    fn parse_date_rejects_non_padded_input() {
        assert!(parse_date("2026-1-01").is_none());
        assert!(parse_date("2026-13-01").is_none());
        assert!(parse_date("abc").is_none());
    }
}
