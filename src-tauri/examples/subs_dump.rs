//! 只读诊断（临时）：打印连接与订阅表的真实状态，用于核对前端开关与库的一致性。
//! 用法：cargo run --example subs_dump

use rusqlite::Connection;

fn main() {
    let dir = std::env::var("APPDATA").expect("APPDATA not set");
    let path = std::path::Path::new(&dir).join("com.dragonfly.desktop").join("dragonfly.db");
    let conn = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|e| panic!("open {:?}: {e}", path));
    let mut stmt = conn
        .prepare("SELECT id, name, host FROM connections ORDER BY name")
        .unwrap();
    let conns: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (id, name, host) in &conns {
        println!("== {name}  ({host})  id={id}");
        let mut s = conn
            .prepare("SELECT topic, qos, active FROM subscriptions WHERE connection_id=?1 ORDER BY active DESC, created_at")
            .unwrap();
        let rows = s
            .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))
            .unwrap();
        for row in rows {
            let (topic, qos, active) = row.unwrap();
            println!("   [{:>3}] qos={} topic={}", if active != 0 { "ON" } else { "OFF" }, qos, topic);
        }
    }
}
