//! 只读诊断（临时）：打印每个连接的消息行数与最新消息落库时间，用于排查"断开后消息仍在刷"。
//! 用法：cargo run --example db_tail

use rusqlite::Connection;

fn main() {
    let dir = std::env::var("APPDATA").expect("APPDATA not set");
    let path = std::path::Path::new(&dir).join("com.mqttxx.desktop").join("mqttxx.db");
    let conn = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|e| panic!("open {:?}: {e}", path));
    let mut stmt = conn
        .prepare("SELECT connection_id, COUNT(*), MAX(ts) FROM messages GROUP BY connection_id")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .unwrap();
    let mut any = false;
    for row in rows {
        let (cid, n, ts) = row.unwrap();
        any = true;
        let secs = ts / 1000;
        let ms = ts % 1000;
        let t = chrono_like(secs);
        println!("{cid}  count={n}  latest={t}.{ms:03}");
    }
    if !any {
        println!("(no rows)");
    }
}

/// 无 chrono 依赖的简易 UTC+8 格式化（诊断用，容忍夏令时误差）
fn chrono_like(unix_secs: i64) -> String {
    // 粗略本地化：UTC+8
    let secs = unix_secs + 8 * 3600;
    let days = secs / 86400;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // 自 1970-01-01 起的日期（诊断够用）
    let mut y = 1970i64;
    let mut d = days;
    loop {
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let len = if leap { 366 } else { 365 };
        if d < len {
            break;
        }
        d -= len;
        y += 1;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let ml = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut mo = 1;
    let mut dd = d;
    for len in ml {
        if dd < len {
            break;
        }
        dd -= len;
        mo += 1;
    }
    format!("{y}-{mo:02}-{dd:02} {h:02}:{m:02}:{s:02}")
}
// 本次诊断临时追加：打印连接配置与订阅
