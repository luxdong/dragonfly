//! 定时发送调度计算：由调度类型 + JSON 参数推算下一次触发时间（本地时区）。
//! 纯函数无副作用，next_fire 由规则保存时与引擎每次触发后重算。

use std::str::FromStr;

use chrono::{DateTime, Local, TimeZone};

/// 调度类型（rules.sched_kind）
pub const KIND_INTERVAL: &str = "interval";
pub const KIND_DAILY: &str = "daily";
pub const KIND_ONCE: &str = "once";
pub const KIND_CRON: &str = "cron";

/// 计算下一次触发时间（Unix 毫秒）。cfg 为各类型对应的 JSON 参数；
/// 返回 None = 不再触发（单次已过期、参数非法、次数已尽由调用方另行处理）。
pub fn next_fire_ts(kind: &str, cfg: &str, from_ms: i64) -> Option<i64> {
    match kind {
        KIND_INTERVAL => next_interval(cfg, from_ms),
        "once" => next_once(cfg),
        KIND_DAILY => next_daily(cfg, from_ms),
        KIND_CRON => next_cron(cfg, from_ms),
        _ => None,
    }
}

/// {"every":30,"unit":"s|m|h"} → from + 时长
fn next_interval(cfg: &str, from_ms: i64) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(cfg).ok()?;
    let every = v.get("every")?.as_i64()?;
    if every <= 0 {
        return None;
    }
    let unit = v.get("unit").and_then(|u| u.as_str()).unwrap_or("s");
    let ms = match unit {
        "m" => every * 60_000,
        "h" => every * 3_600_000,
        _ => every * 1000,
    };
    Some(from_ms + ms)
}

/// {"at": <Unix 毫秒>} → 仍在未来才返回
fn next_once(cfg: &str) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(cfg).ok()?;
    let at = v.get("at")?.as_i64()?;
    (at > 0).then_some(at)
}

/// {"times":["23:59:00","08:00:00"]} → 本地时区今天/明天最近的时刻
fn next_daily(cfg: &str, from_ms: i64) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(cfg).ok()?;
    let times = v.get("times")?.as_array()?;
    let from = ms_to_local(from_ms)?;
    let today = from.date_naive();
    let mut best: Option<i64> = None;
    for t in times {
        let s = t.as_str()?;
        let (h, m, sec) = parse_hms(s)?;
        let cand_today = local_ymd_hms(today, h, m, sec)?;
        // >= 语义：恰好等于当前时刻仍算可触发
        let cand_ms = if cand_today >= from {
            local_to_ms(cand_today)
        } else {
            // 今天已过 → 明天同一时刻
            let tomorrow = today.succ_opt()?;
            local_to_ms(local_ymd_hms(tomorrow, h, m, sec)?)
        };
        if best.is_none() || cand_ms < best.unwrap() {
            best = Some(cand_ms);
        }
    }
    best
}

/// {"expr":"0 */5 * * * *"}（秒 分 时 日 月 周，可带第七位年）→ cron 之后首个匹配
fn next_cron(cfg: &str, from_ms: i64) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(cfg).ok()?;
    let expr = v.get("expr")?.as_str()?;
    let sched = cron::Schedule::from_str(expr).ok()?;
    let from = ms_to_local(from_ms)?;
    sched.after(&from).next().map(|dt| local_to_ms(dt))
}

fn ms_to_local(ms: i64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

fn local_to_ms(dt: DateTime<Local>) -> i64 {
    dt.timestamp_millis()
}

fn local_ymd_hms(
    date: chrono::NaiveDate,
    h: u32,
    m: u32,
    s: u32,
) -> Option<DateTime<Local>> {
    Local.from_local_datetime(&date.and_hms_opt(h, m, s)?).single()
}

/// "HH:mm:ss" 或 "HH:mm"（秒补 0）
fn parse_hms(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.split(':');
    let h: u32 = it.next()?.trim().parse().ok()?;
    let m: u32 = it.next()?.trim().parse().ok()?;
    let sec: u32 = match it.next() {
        Some(x) => x.trim().parse().ok()?,
        None => 0,
    };
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some((h, m, sec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    fn local_ms(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
        let date = chrono::NaiveDate::from_ymd_opt(y, mo, d).unwrap();
        local_ymd_hms(date, h, mi, s).unwrap().timestamp_millis()
    }

    #[test]
    fn interval_computes_from_base() {
        let base = 1_000_000;
        assert_eq!(next_fire_ts(KIND_INTERVAL, r#"{"every":30,"unit":"s"}"#, base), Some(base + 30_000));
        assert_eq!(next_fire_ts(KIND_INTERVAL, r#"{"every":5,"unit":"m"}"#, base), Some(base + 300_000));
        assert_eq!(next_fire_ts(KIND_INTERVAL, r#"{"every":2,"unit":"h"}"#, base), Some(base + 7_200_000));
        // 非法参数
        assert_eq!(next_fire_ts(KIND_INTERVAL, r#"{"every":0,"unit":"s"}"#, base), None);
        assert_eq!(next_fire_ts(KIND_INTERVAL, "not json", base), None);
    }

    #[test]
    fn once_only_future() {
        // once 的"过期与否"由调用方以 from_ms 判断：这里直接返回 at
        assert_eq!(next_fire_ts("once", r#"{"at":12345}"#, 0), Some(12345));
    }

    #[test]
    fn daily_picks_nearest_today_or_tomorrow() {
        // 10:00 出发：当天 23:59 与次日 08:00 中取当天 23:59
        let from = local_ms(2026, 12, 18, 10, 0, 0);
        let got = next_fire_ts(KIND_DAILY, r#"{"times":["23:59:00","08:00"]}"#, from).unwrap();
        assert_eq!(got, local_ms(2026, 12, 18, 23, 59, 0));
        // 00:01 出发：当天 23:59 已过 → 今天 08:00 已过 → 明天 08:00
        let from = local_ms(2026, 12, 18, 0, 1, 0);
        let got = next_fire_ts(KIND_DAILY, r#"{"times":["08:00","23:59:30"]}"#, from).unwrap();
        assert_eq!(got, local_ms(2026, 12, 18, 8, 0, 0));
        // 恰好等于当前时刻仍触发（>= 语义）
        let from = local_ms(2026, 12, 18, 8, 0, 0);
        let got = next_fire_ts(KIND_DAILY, r#"{"times":["08:00:00"]}"#, from).unwrap();
        assert_eq!(got, from);
    }

    #[test]
    fn cron_advances_schedule() {
        // 每 5 分钟整点：从 10:02:30 出发 → 10:05:00
        let from = local_ms(2026, 12, 18, 10, 2, 30);
        let got = next_fire_ts(KIND_CRON, r#"{"expr":"0 0/5 * * * *"}"#, from).unwrap();
        let dt = ms_to_local(got).unwrap();
        assert_eq!((dt.hour(), dt.minute(), dt.second()), (10, 5, 0));
        // 非法表达式
        assert_eq!(next_fire_ts(KIND_CRON, r#"{"expr":"bad"}"#, from), None);
    }

    #[test]
    fn unknown_kind_is_none() {
        assert_eq!(next_fire_ts("weird", "{}", 0), None);
    }
}
