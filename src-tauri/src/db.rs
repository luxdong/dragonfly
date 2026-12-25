use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub struct Db(pub std::sync::Mutex<Connection>);

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- schema

/// 最新建表语句（新库直接建到最新版并标记 user_version = 11）
const SCHEMA_LATEST: &str = r#"
CREATE TABLE IF NOT EXISTS connections (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  client_id TEXT NOT NULL DEFAULT '',
  host TEXT NOT NULL,
  port INTEGER NOT NULL DEFAULT 1883,
  username TEXT,
  password TEXT,
  protocol TEXT NOT NULL DEFAULT 'mqtt',
  ws_path TEXT NOT NULL DEFAULT '/mqtt',
  protocol_version INTEGER NOT NULL DEFAULT 4,
  ssl INTEGER NOT NULL DEFAULT 0,
  ssl_insecure INTEGER NOT NULL DEFAULT 0,
  ca TEXT NOT NULL DEFAULT '',
  client_cert TEXT NOT NULL DEFAULT '',
  client_key TEXT NOT NULL DEFAULT '',
  ca_name TEXT NOT NULL DEFAULT '',
  client_cert_name TEXT NOT NULL DEFAULT '',
  client_key_name TEXT NOT NULL DEFAULT '',
  will_topic TEXT NOT NULL DEFAULT '',
  will_payload TEXT NOT NULL DEFAULT '',
  will_qos INTEGER NOT NULL DEFAULT 0,
  will_retain INTEGER NOT NULL DEFAULT 0,
  keepalive INTEGER NOT NULL DEFAULT 60,
  clean_session INTEGER NOT NULL DEFAULT 1,
  connect_timeout INTEGER NOT NULL DEFAULT 10,
  auto_resub INTEGER NOT NULL DEFAULT 1,
  description TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS subscriptions (
  id TEXT PRIMARY KEY,
  connection_id TEXT NOT NULL,
  topic TEXT NOT NULL,
  qos INTEGER NOT NULL DEFAULT 0,
  color TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  active INTEGER NOT NULL DEFAULT 1,
  alias TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_subscriptions_conn ON subscriptions(connection_id);
CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  direction INTEGER NOT NULL,
  topic TEXT NOT NULL,
  qos INTEGER NOT NULL DEFAULT 0,
  retain INTEGER NOT NULL DEFAULT 0,
  payload TEXT NOT NULL DEFAULT '',
  payload_binary INTEGER NOT NULL DEFAULT 0,
  ts INTEGER NOT NULL,
  origin INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_messages_conn_ts ON messages(connection_id, ts DESC);
CREATE TABLE IF NOT EXISTS rules (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  name TEXT NOT NULL,
  topic TEXT NOT NULL,
  payload TEXT NOT NULL DEFAULT '',
  qos INTEGER NOT NULL DEFAULT 0,
  retain INTEGER NOT NULL DEFAULT 0,
  sched_kind TEXT NOT NULL,
  sched_cfg TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1,
  next_fire_ts INTEGER,
  run_count INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rules_conn ON rules(connection_id);
CREATE TABLE IF NOT EXISTS rule_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  rule_id INTEGER NOT NULL,
  fire_ts INTEGER NOT NULL,
  status TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_rule_runs_rule ON rule_runs(rule_id, id DESC);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS publish_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  topic TEXT NOT NULL,
  qos INTEGER NOT NULL DEFAULT 0,
  retain INTEGER NOT NULL DEFAULT 0,
  payload TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 0,
  alias TEXT NOT NULL DEFAULT '',
  group_id INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_publish_history_conn ON publish_history(connection_id, ts DESC);
CREATE TABLE IF NOT EXISTS publish_groups (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  name TEXT NOT NULL,
  created_ts INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_publish_groups_conn ON publish_groups(connection_id, id);
CREATE TABLE IF NOT EXISTS env_vars (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  key TEXT NOT NULL UNIQUE,
  value TEXT NOT NULL DEFAULT ''
);
"#;

/// v1 → v2：补齐 protocol / ws_path / 双向证书 / 遗嘱消息列
const MIGRATE_V2: &str = r#"
ALTER TABLE connections ADD COLUMN protocol TEXT NOT NULL DEFAULT 'mqtt';
ALTER TABLE connections ADD COLUMN ws_path TEXT NOT NULL DEFAULT '/mqtt';
ALTER TABLE connections ADD COLUMN client_cert TEXT NOT NULL DEFAULT '';
ALTER TABLE connections ADD COLUMN client_key TEXT NOT NULL DEFAULT '';
ALTER TABLE connections ADD COLUMN will_topic TEXT NOT NULL DEFAULT '';
ALTER TABLE connections ADD COLUMN will_payload TEXT NOT NULL DEFAULT '';
ALTER TABLE connections ADD COLUMN will_qos INTEGER NOT NULL DEFAULT 0;
ALTER TABLE connections ADD COLUMN will_retain INTEGER NOT NULL DEFAULT 0;
"#;

/// v2 → v3：发布记录表（独立于 messages，清空消息不影响发布历史）
const MIGRATE_V3: &str = r#"
CREATE TABLE IF NOT EXISTS publish_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  topic TEXT NOT NULL,
  qos INTEGER NOT NULL DEFAULT 0,
  retain INTEGER NOT NULL DEFAULT 0,
  payload TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_publish_history_conn ON publish_history(connection_id, ts DESC);
"#;

/// v3 → v4：收藏标记（收藏记录不参与容量淘汰）
const MIGRATE_V4: &str = r#"
ALTER TABLE publish_history ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
"#;

/// v4 → v5：连接超时默认 30s → 10s。黑洞网络（SYN/CONNACK 无应答）下单次重连
/// 尝试不再烧满 30s（对齐 MQTTX 的 connectTimeout=10）；仅调整仍为旧默认值的行
const MIGRATE_V5: &str = r#"
UPDATE connections SET connect_timeout = 10 WHERE connect_timeout = 30;
"#;

/// v5 → v6：订阅记录两态化。取消订阅不再删行（active=0 保留为历史，
/// 重订阅激活），连接时只自动重订阅 active=1 的行
const MIGRATE_V6: &str = r#"
ALTER TABLE subscriptions ADD COLUMN active INTEGER NOT NULL DEFAULT 1;
"#;

/// v6 → v7：连接证书补充原始文件名（编辑表单回显用；此前只存内容，
/// 重新编辑时文件名只能显示占位名）
const MIGRATE_V7: &str = r#"
ALTER TABLE connections ADD COLUMN ca_name TEXT NOT NULL DEFAULT '';
ALTER TABLE connections ADD COLUMN client_cert_name TEXT NOT NULL DEFAULT '';
ALTER TABLE connections ADD COLUMN client_key_name TEXT NOT NULL DEFAULT '';
"#;

/// v7 → v8：订阅别名备注（列表展示用，不影响 broker 下发）
const MIGRATE_V8: &str = r#"
ALTER TABLE subscriptions ADD COLUMN alias TEXT NOT NULL DEFAULT '';
"#;

/// v8 → v9：发布记录别名备注（列表展示用，不影响 broker 下发）+ 应用内环境变量表
/// （发布消息时可作动态值插入，如 ${env.NAME}）
const MIGRATE_V9: &str = r#"
ALTER TABLE publish_history ADD COLUMN alias TEXT NOT NULL DEFAULT '';
CREATE TABLE IF NOT EXISTS env_vars (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  key TEXT NOT NULL UNIQUE,
  value TEXT NOT NULL DEFAULT ''
);
"#;

/// v9 → v10：定时发送规则表 + 运行记录表 + 消息来源标记（origin=1 为定时引擎自动发送，
/// 进消息列表带自动标记、不进发布历史）
const MIGRATE_V10: &str = r#"
ALTER TABLE messages ADD COLUMN origin INTEGER NOT NULL DEFAULT 0;
CREATE TABLE IF NOT EXISTS rules (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  name TEXT NOT NULL,
  topic TEXT NOT NULL,
  payload TEXT NOT NULL DEFAULT '',
  qos INTEGER NOT NULL DEFAULT 0,
  retain INTEGER NOT NULL DEFAULT 0,
  sched_kind TEXT NOT NULL,
  sched_cfg TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1,
  next_fire_ts INTEGER,
  run_count INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rules_conn ON rules(connection_id);
CREATE TABLE IF NOT EXISTS rule_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  rule_id INTEGER NOT NULL,
  fire_ts INTEGER NOT NULL,
  status TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_rule_runs_rule ON rule_runs(rule_id, id DESC);
"#;

/// v10 → v11：发布记录收藏分组（每连接独立）。记录拖入分组 = 收藏 + 归组；
/// 删组时组内记录回到未分组收藏
const MIGRATE_V11: &str = r#"
ALTER TABLE publish_history ADD COLUMN group_id INTEGER NOT NULL DEFAULT 0;
CREATE TABLE IF NOT EXISTS publish_groups (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  connection_id TEXT NOT NULL,
  name TEXT NOT NULL,
  created_ts INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_publish_groups_conn ON publish_groups(connection_id, id);
"#;

pub fn open(path: &std::path::Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    register_topic_match(&conn)?;
    migrate(&conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> Result<(), rusqlite::Error> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match version {
        0 => {
            conn.execute_batch(SCHEMA_LATEST)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        1 => {
            conn.execute_batch(MIGRATE_V2)?;
            conn.execute_batch(MIGRATE_V3)?;
            conn.execute_batch(MIGRATE_V4)?;
            conn.execute_batch(MIGRATE_V5)?;
            conn.execute_batch(MIGRATE_V6)?;
            conn.execute_batch(MIGRATE_V7)?;
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        2 => {
            conn.execute_batch(MIGRATE_V3)?;
            conn.execute_batch(MIGRATE_V4)?;
            conn.execute_batch(MIGRATE_V5)?;
            conn.execute_batch(MIGRATE_V6)?;
            conn.execute_batch(MIGRATE_V7)?;
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        3 => {
            conn.execute_batch(MIGRATE_V4)?;
            conn.execute_batch(MIGRATE_V5)?;
            conn.execute_batch(MIGRATE_V6)?;
            conn.execute_batch(MIGRATE_V7)?;
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        4 => {
            conn.execute_batch(MIGRATE_V5)?;
            conn.execute_batch(MIGRATE_V6)?;
            conn.execute_batch(MIGRATE_V7)?;
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        5 => {
            conn.execute_batch(MIGRATE_V6)?;
            conn.execute_batch(MIGRATE_V7)?;
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        6 => {
            conn.execute_batch(MIGRATE_V7)?;
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        7 => {
            conn.execute_batch(MIGRATE_V8)?;
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        8 => {
            conn.execute_batch(MIGRATE_V9)?;
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        9 => {
            conn.execute_batch(MIGRATE_V10)?;
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        10 => {
            conn.execute_batch(MIGRATE_V11)?;
            conn.pragma_update(None, "user_version", 11)?;
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------- models

/// 合法传输协议（与前端协议下拉一致）
pub const PROTOCOLS: [&str; 4] = ["mqtt", "mqtts", "ws", "wss"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub client_id: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    /// mqtt | mqtts | ws | wss
    pub protocol: String,
    /// WebSocket 路径（ws/wss 用），默认 /mqtt
    pub ws_path: String,
    /// 4 = MQTT 3.1.1, 5 = MQTT 5.0
    pub protocol_version: u8,
    /// 派生字段：protocol 是否为 TLS（mqtts/wss），落库时同步
    pub ssl: bool,
    pub ssl_insecure: bool,
    /// CA 证书 PEM 内容（可选，空则用系统根证书）
    pub ca: String,
    /// CA 证书原始文件名（编辑表单回显用）
    pub ca_name: String,
    /// 客户端证书 PEM 内容（双向认证，可选）
    pub client_cert: String,
    /// 客户端证书原始文件名（编辑表单回显用）
    pub client_cert_name: String,
    /// 客户端私钥 PEM 内容（双向认证，可选）
    pub client_key: String,
    /// 客户端私钥原始文件名（编辑表单回显用）
    pub client_key_name: String,
    pub will_topic: String,
    pub will_payload: String,
    pub will_qos: u8,
    pub will_retain: bool,
    pub keepalive: u32,
    pub clean_session: bool,
    pub connect_timeout: u64,
    pub auto_resub: bool,
    pub description: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ConnectionProfile {
    pub fn is_tls(&self) -> bool {
        matches!(self.protocol.as_str(), "mqtts" | "wss")
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInput {
    pub id: Option<String>,
    pub name: String,
    pub client_id: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub protocol: Option<String>,
    pub ws_path: Option<String>,
    pub protocol_version: Option<u8>,
    pub ssl_insecure: Option<bool>,
    pub ca: Option<String>,
    pub ca_name: Option<String>,
    pub client_cert: Option<String>,
    pub client_cert_name: Option<String>,
    pub client_key: Option<String>,
    pub client_key_name: Option<String>,
    pub will_topic: Option<String>,
    pub will_payload: Option<String>,
    pub will_qos: Option<u8>,
    pub will_retain: Option<bool>,
    pub keepalive: Option<u32>,
    pub clean_session: Option<bool>,
    pub connect_timeout: Option<u64>,
    pub auto_resub: Option<bool>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub connection_id: String,
    pub topic: String,
    pub qos: u8,
    pub color: String,
    pub created_at: i64,
    /// false = 已退订的历史记录（保留供一键重订阅），连接时只重订阅 true 的行
    pub active: bool,
    /// 别名备注（仅订阅列表展示用，不影响 broker 下发；空串 = 未设置）
    pub alias: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRecord {
    pub id: i64,
    pub connection_id: String,
    /// 0 = received, 1 = published by this client
    pub direction: u8,
    pub topic: String,
    pub qos: u8,
    pub retain: bool,
    pub payload: String,
    pub payload_binary: bool,
    pub ts: i64,
    /// 0 = 手动/普通消息，1 = 定时引擎自动发送（前端展示自动标记）
    pub origin: u8,
}

/// 发布记录（每连接独立的发布历史，LRU 去重，容量受控；收藏不参与淘汰）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRecord {
    pub id: i64,
    pub topic: String,
    pub qos: u8,
    pub retain: bool,
    pub payload: String,
    pub ts: i64,
    pub pinned: bool,
    /// 别名备注（仅发布历史列表展示用；空串 = 未设置）
    pub alias: String,
    /// 收藏分组 id（0 = 未分组；取消收藏后保留分组记忆，重新收藏自动回原组）
    pub group_id: i64,
}

/// 发布记录收藏分组（每连接独立，删除时组内记录回到未分组收藏）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishGroup {
    pub id: i64,
    pub name: String,
}

/// 应用内环境变量（发布消息时可作动态值 ${env.key} 插入）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvVar {
    pub id: i64,
    pub key: String,
    pub value: String,
}

// ---------------------------------------------------------------- connections

const CONN_COLS: &str = "id, name, client_id, host, port, username, password, protocol, ws_path, \
protocol_version, ssl, ssl_insecure, ca, ca_name, client_cert, client_cert_name, client_key, client_key_name, \
will_topic, will_payload, will_qos, will_retain, \
keepalive, clean_session, connect_timeout, auto_resub, description, created_at, updated_at";

fn connection_from_row(row: &rusqlite::Row) -> rusqlite::Result<ConnectionProfile> {
    Ok(ConnectionProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        client_id: row.get(2)?,
        host: row.get(3)?,
        port: row.get::<_, i64>(4)? as u16,
        username: row.get(5)?,
        password: row.get(6)?,
        protocol: row.get(7)?,
        ws_path: row.get(8)?,
        protocol_version: row.get::<_, i64>(9)? as u8,
        ssl: row.get::<_, i64>(10)? != 0,
        ssl_insecure: row.get::<_, i64>(11)? != 0,
        ca: row.get(12)?,
        ca_name: row.get(13)?,
        client_cert: row.get(14)?,
        client_cert_name: row.get(15)?,
        client_key: row.get(16)?,
        client_key_name: row.get(17)?,
        will_topic: row.get(18)?,
        will_payload: row.get(19)?,
        will_qos: row.get::<_, i64>(20)? as u8,
        will_retain: row.get::<_, i64>(21)? != 0,
        keepalive: row.get::<_, i64>(22)? as u32,
        clean_session: row.get::<_, i64>(23)? != 0,
        connect_timeout: row.get::<_, i64>(24)? as u64,
        auto_resub: row.get::<_, i64>(25)? != 0,
        description: row.get(26)?,
        created_at: row.get(27)?,
        updated_at: row.get(28)?,
    })
}

pub fn list_connections(conn: &Connection) -> Result<Vec<ConnectionProfile>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!("SELECT {CONN_COLS} FROM connections ORDER BY created_at DESC"))?;
    let rows = stmt.query_map([], connection_from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_connection(conn: &Connection, id: &str) -> Result<Option<ConnectionProfile>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!("SELECT {CONN_COLS} FROM connections WHERE id = ?1"))?;
    let mut rows = stmt.query_map(params![id], connection_from_row)?;
    match rows.next() {
        Some(row) => Ok(Some(row?)),
        None => Ok(None),
    }
}

pub fn gen_client_id() -> String {
    format!("dragonfly-{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

pub fn save_connection(conn: &Connection, input: ConnectionInput) -> Result<ConnectionProfile, rusqlite::Error> {
    let now = now_ms();
    let protocol = input
        .protocol
        .filter(|p| PROTOCOLS.contains(&p.as_str()))
        .unwrap_or_else(|| "mqtt".to_string());
    let ssl = matches!(protocol.as_str(), "mqtts" | "wss");

    match input.id {
        Some(id) => {
            conn.execute(
                "UPDATE connections SET name=?2, client_id=?3, host=?4, port=?5, username=?6, password=?7, \
                 protocol=?8, ws_path=?9, protocol_version=?10, ssl=?11, ssl_insecure=?12, ca=?13, ca_name=?14, \
                 client_cert=?15, client_cert_name=?16, client_key=?17, client_key_name=?18, \
                 will_topic=?19, will_payload=?20, will_qos=?21, will_retain=?22, \
                 keepalive=?23, clean_session=?24, connect_timeout=?25, auto_resub=?26, description=?27, updated_at=?28 \
                 WHERE id=?1",
                params![
                    id,
                    input.name,
                    input.client_id.unwrap_or_default(),
                    input.host,
                    input.port as i64,
                    input.username,
                    input.password,
                    protocol,
                    input.ws_path.unwrap_or_else(|| "/mqtt".into()),
                    input.protocol_version.unwrap_or(4) as i64,
                    ssl as i64,
                    input.ssl_insecure.unwrap_or(false) as i64,
                    input.ca.unwrap_or_default(),
                    input.ca_name.unwrap_or_default(),
                    input.client_cert.unwrap_or_default(),
                    input.client_cert_name.unwrap_or_default(),
                    input.client_key.unwrap_or_default(),
                    input.client_key_name.unwrap_or_default(),
                    input.will_topic.unwrap_or_default(),
                    input.will_payload.unwrap_or_default(),
                    input.will_qos.unwrap_or(0) as i64,
                    input.will_retain.unwrap_or(false) as i64,
                    input.keepalive.unwrap_or(60) as i64,
                    input.clean_session.unwrap_or(true) as i64,
                    input.connect_timeout.unwrap_or(30) as i64,
                    input.auto_resub.unwrap_or(true) as i64,
                    input.description.unwrap_or_default(),
                    now,
                ],
            )?;
            get_connection(conn, &id)?
                .ok_or(rusqlite::Error::QueryReturnedNoRows)
        }
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO connections (id, name, client_id, host, port, username, password, protocol, ws_path, \
                 protocol_version, ssl, ssl_insecure, ca, ca_name, client_cert, client_cert_name, client_key, client_key_name, \
                 will_topic, will_payload, will_qos, will_retain, \
                 keepalive, clean_session, connect_timeout, auto_resub, description, created_at, updated_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)",
                params![
                    id,
                    input.name,
                    input.client_id.unwrap_or_else(|| gen_client_id()),
                    input.host,
                    input.port as i64,
                    input.username,
                    input.password,
                    protocol,
                    input.ws_path.unwrap_or_else(|| "/mqtt".into()),
                    input.protocol_version.unwrap_or(4) as i64,
                    ssl as i64,
                    input.ssl_insecure.unwrap_or(false) as i64,
                    input.ca.unwrap_or_default(),
                    input.ca_name.unwrap_or_default(),
                    input.client_cert.unwrap_or_default(),
                    input.client_cert_name.unwrap_or_default(),
                    input.client_key.unwrap_or_default(),
                    input.client_key_name.unwrap_or_default(),
                    input.will_topic.unwrap_or_default(),
                    input.will_payload.unwrap_or_default(),
                    input.will_qos.unwrap_or(0) as i64,
                    input.will_retain.unwrap_or(false) as i64,
                    input.keepalive.unwrap_or(60) as i64,
                    input.clean_session.unwrap_or(true) as i64,
                    input.connect_timeout.unwrap_or(30) as i64,
                    input.auto_resub.unwrap_or(true) as i64,
                    input.description.unwrap_or_default(),
                    now,
                    now,
                ],
            )?;
            Ok(get_connection(conn, &id)?.expect("row just inserted"))
        }
    }
}

pub fn delete_connection(conn: &Connection, id: &str) -> Result<(), rusqlite::Error> {
    conn.execute("DELETE FROM subscriptions WHERE connection_id = ?1", params![id])?;
    conn.execute("DELETE FROM messages WHERE connection_id = ?1", params![id])?;
    conn.execute("DELETE FROM publish_history WHERE connection_id = ?1", params![id])?;
    conn.execute("DELETE FROM publish_groups WHERE connection_id = ?1", params![id])?;
    // 定时规则连同运行记录一并清理（运行记录无 connection_id，按规则 id 删）
    conn.execute(
        "DELETE FROM rule_runs WHERE rule_id IN (SELECT id FROM rules WHERE connection_id = ?1)",
        params![id],
    )?;
    conn.execute("DELETE FROM rules WHERE connection_id = ?1", params![id])?;
    conn.execute("DELETE FROM connections WHERE id = ?1", params![id])?;
    Ok(())
}

// ---------------------------------------------------------------- subscriptions

/// 返回活跃 + 历史全部记录；活跃在前、各按创建序
pub fn list_subscriptions(conn: &Connection, connection_id: &str) -> Result<Vec<Subscription>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, connection_id, topic, qos, color, created_at, active, alias FROM subscriptions WHERE connection_id = ?1 ORDER BY active DESC, created_at ASC",
    )?;
    let rows = stmt.query_map(params![connection_id], |row| {
        Ok(Subscription {
            id: row.get(0)?,
            connection_id: row.get(1)?,
            topic: row.get(2)?,
            qos: row.get::<_, i64>(3)? as u8,
            color: row.get(4)?,
            created_at: row.get(5)?,
            active: row.get::<_, i64>(6)? != 0,
            alias: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn add_subscription(
    conn: &Connection,
    connection_id: &str,
    topic: &str,
    qos: u8,
) -> Result<Subscription, rusqlite::Error> {
    let sub = Subscription {
        id: uuid::Uuid::new_v4().to_string(),
        connection_id: connection_id.to_string(),
        topic: topic.to_string(),
        qos,
        color: String::new(),
        created_at: now_ms(),
        active: true,
        alias: String::new(),
    };
    conn.execute(
        "INSERT INTO subscriptions (id, connection_id, topic, qos, color, created_at, active, alias) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![sub.id, sub.connection_id, sub.topic, sub.qos as i64, sub.color, sub.created_at, sub.active as i64, sub.alias],
    )?;
    Ok(sub)
}

/// 切换订阅记录的活跃态：退订（false）保留行与 QoS 作为历史；激活（true）恢复订阅。
/// qos 提供时同时覆盖（输入框对历史记录重新订阅用）
pub fn set_subscription_active(
    conn: &Connection,
    id: &str,
    active: bool,
    qos: Option<u8>,
) -> Result<(), rusqlite::Error> {
    match qos {
        Some(q) => conn.execute(
            "UPDATE subscriptions SET active = ?1, qos = ?2 WHERE id = ?3",
            params![active as i64, q as i64, id],
        ),
        None => conn.execute("UPDATE subscriptions SET active = ?1 WHERE id = ?2", params![active as i64, id]),
    }?;
    Ok(())
}

/// 设置订阅别名备注（空串 = 清除）
pub fn rename_subscription(conn: &Connection, id: &str, alias: &str) -> Result<(), rusqlite::Error> {
    conn.execute("UPDATE subscriptions SET alias = ?1 WHERE id = ?2", params![alias, id])?;
    Ok(())
}

/// 彻底删除订阅记录（仅历史记录提供入口）
pub fn delete_subscription(conn: &Connection, id: &str) -> Result<(), rusqlite::Error> {
    conn.execute("DELETE FROM subscriptions WHERE id = ?1", params![id])?;
    Ok(())
}

// ---------------------------------------------------------------- messages

pub fn insert_messages(conn: &Connection, messages: &mut [MessageRecord]) -> Result<(), rusqlite::Error> {
    let tx = conn.unchecked_transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO messages (connection_id, direction, topic, qos, retain, payload, payload_binary, ts, origin) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        for m in messages.iter_mut() {
            stmt.execute(params![
                m.connection_id,
                m.direction as i64,
                m.topic,
                m.qos as i64,
                m.retain as i64,
                m.payload,
                m.payload_binary as i64,
                m.ts,
                m.origin as i64,
            ])?;
            m.id = tx.last_insert_rowid();
        }
    }
    tx.commit()?;
    Ok(())
}

fn message_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageRecord> {
    Ok(MessageRecord {
        id: row.get(0)?,
        connection_id: row.get(1)?,
        direction: row.get::<_, i64>(2)? as u8,
        topic: row.get(3)?,
        qos: row.get::<_, i64>(4)? as u8,
        retain: row.get::<_, i64>(5)? != 0,
        payload: row.get(6)?,
        payload_binary: row.get::<_, i64>(7)? != 0,
        ts: row.get(8)?,
        origin: row.get::<_, i64>(9)? as u8,
    })
}

pub fn list_messages(
    conn: &Connection,
    connection_id: &str,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<MessageRecord>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, connection_id, direction, topic, qos, retain, payload, payload_binary, ts, origin FROM messages \
         WHERE connection_id = ?1 AND (?2 IS NULL OR ts < ?2) ORDER BY ts DESC, id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![connection_id, before, limit], message_from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn clear_messages(conn: &Connection, connection_id: &str) -> Result<(), rusqlite::Error> {
    conn.execute("DELETE FROM messages WHERE connection_id = ?1", params![connection_id])?;
    Ok(())
}

// ---------------------------------------------------------------- message search / export

/// MQTT 通配符匹配，与前端 `MessageList.vue` 的 `topicMatch` 规则一致：
/// 空 pattern 或单独 `#` 全匹配；`#` 匹配剩余所有层级；`+` 匹配恰好一个层级。
/// LIKE 表达不了“`+` 不跨 `/`”，故注册成 SQL 标量函数供筛选与导出共用。
pub fn topic_match(pattern: &str, topic: &str) -> bool {
    if pattern == "#" || pattern.is_empty() {
        return true;
    }
    let fs: Vec<&str> = pattern.split('/').collect();
    let ts: Vec<&str> = topic.split('/').collect();
    for (i, f) in fs.iter().enumerate() {
        if *f == "#" {
            return true;
        }
        if *f == "+" {
            continue;
        }
        if ts.get(i) != Some(f) {
            return false;
        }
    }
    fs.len() == ts.len()
}

pub fn register_topic_match(conn: &Connection) -> Result<(), rusqlite::Error> {
    use rusqlite::functions::FunctionFlags;
    conn.create_scalar_function(
        "topic_match",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let pattern: Option<String> = ctx.get(0)?;
            let topic: Option<String> = ctx.get(1)?;
            Ok(topic_match(
                pattern.as_deref().unwrap_or(""),
                topic.as_deref().unwrap_or(""),
            ))
        },
    )
}

/// 消息筛选条件：查询与导出共用，保证“所见即所得”。
/// 各条件之间 AND，空串/0 条件不参与过滤。
pub struct MessageFilter {
    pub connection_id: String,
    /// MQTT 通配符模式（订阅面板 chip），空串不过滤
    pub topic_pattern: String,
    /// topic 子串（SQLite LIKE，ASCII 不区分大小写），空串不过滤
    pub topic_sub: String,
    /// payload 子串（SQLite LIKE，ASCII 不区分大小写），空串不过滤
    pub payload_sub: String,
    /// 开始时间（Unix 毫秒，0 = 不限；双端均含）
    pub from_ts: i64,
    /// 结束时间（Unix 毫秒，0 = 不限；双端均含）
    pub to_ts: i64,
}

impl MessageFilter {
    pub fn new(
        connection_id: String,
        topic_pattern: Option<String>,
        topic_sub: Option<String>,
        payload_sub: Option<String>,
    ) -> Self {
        Self {
            connection_id,
            topic_pattern: topic_pattern.unwrap_or_default().trim().to_string(),
            topic_sub: topic_sub.unwrap_or_default().trim().to_string(),
            payload_sub: payload_sub.unwrap_or_default().trim().to_string(),
            from_ts: 0,
            to_ts: 0,
        }
    }

    /// 设置时间范围（毫秒时间戳；None/0 = 该侧不限）
    pub fn with_time_range(mut self, from_ts: Option<i64>, to_ts: Option<i64>) -> Self {
        self.from_ts = from_ts.unwrap_or(0);
        self.to_ts = to_ts.unwrap_or(0);
        self
    }

    /// WHERE 片段，占位符 ?1..?6 =
    /// (connection_id, topic_pattern, topic_sub, payload_sub, from_ts, to_ts)
    fn where_sql() -> &'static str {
        // LIKE 通配符按字面匹配：用户输入经 escape_like 转义后配合 ESCAPE '\'
        r#"connection_id = ?1
           AND (?2 = '' OR topic_match(?2, topic))
           AND (?3 = '' OR topic LIKE '%' || ?3 || '%' ESCAPE '\')
           AND (?4 = '' OR payload LIKE '%' || ?4 || '%' ESCAPE '\')
           AND (?5 = 0 OR ts >= ?5)
           AND (?6 = 0 OR ts <= ?6)"#
    }
}

/// LIKE 通配符转义（配合 `ESCAPE '\'`；反斜杠必须最先替换）
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

impl MessageFilter {
    /// 绑定参数（where_sql 中的 ?1..?4），LIKE 条件在此完成转义与 % 包裹
    fn sql_params(&self) -> [String; 4] {
        [
            self.connection_id.clone(),
            self.topic_pattern.clone(),
            if self.topic_sub.is_empty() {
                String::new()
            } else {
                escape_like(&self.topic_sub)
            },
            if self.payload_sub.is_empty() {
                String::new()
            } else {
                escape_like(&self.payload_sub)
            },
        ]
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSearchPage {
    pub items: Vec<MessageRecord>,
    pub total: i64,
    /// true = total 是真实总数；false = 计数达到上限，total 只代表"至少这么多"
    pub total_exact: bool,
}

/// COUNT 扫描上限：筛选计数超过该值即停止扫描（badge 显示 "{n}+"），
/// 避免大库（数十万行）每次筛选都做无界全表 COUNT。
const SEARCH_COUNT_CAP: i64 = 20_000;

/// 按条件查询消息（ts 游标分页，DESC），同时返回匹配总数（受 SEARCH_COUNT_CAP 封顶）。
pub fn search_messages(
    conn: &Connection,
    filter: &MessageFilter,
    before: Option<i64>,
    limit: i64,
) -> Result<MessageSearchPage, rusqlite::Error> {
    let p = filter.sql_params();
    let total: i64 = conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM (SELECT 1 FROM messages WHERE {} LIMIT {})",
            MessageFilter::where_sql(),
            SEARCH_COUNT_CAP
        ),
        params![p[0], p[1], p[2], p[3], filter.from_ts, filter.to_ts],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(&format!(
        "SELECT id, connection_id, direction, topic, qos, retain, payload, payload_binary, ts, origin \
         FROM messages WHERE {} AND (?7 IS NULL OR ts < ?7) ORDER BY ts DESC, id DESC LIMIT ?8",
        MessageFilter::where_sql()
    ))?;
    let items = stmt
        .query_map(
            params![p[0], p[1], p[2], p[3], filter.from_ts, filter.to_ts, before, limit],
            message_from_row,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MessageSearchPage { items, total, total_exact: total < SEARCH_COUNT_CAP })
}

/// 流式遍历的错误：SQL 或行写出（导出目标文件）任一侧失败
#[derive(Debug)]
pub enum StreamError {
    Sql(rusqlite::Error),
    Io(std::io::Error),
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StreamError::Sql(e) => write!(f, "{e}"),
            StreamError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// 按 ts ASC 流式遍历匹配消息（导出文件最旧在上、最新在下，与界面阅读方向一致），
/// 逐行回调供导出边查边写，不在内存中攒全量。
pub fn stream_messages(
    conn: &Connection,
    filter: &MessageFilter,
    on_row: &mut dyn FnMut(MessageRecord) -> std::io::Result<()>,
) -> Result<u64, StreamError> {
    let p = filter.sql_params();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT id, connection_id, direction, topic, qos, retain, payload, payload_binary, ts, origin \
             FROM messages WHERE {} ORDER BY ts ASC, id ASC",
            MessageFilter::where_sql()
        ))
        .map_err(StreamError::Sql)?;
    let mut rows = stmt
        .query(params![p[0], p[1], p[2], p[3], filter.from_ts, filter.to_ts])
        .map_err(StreamError::Sql)?;
    let mut count = 0u64;
    while let Some(row) = rows.next().map_err(StreamError::Sql)? {
        let rec = message_from_row(row).map_err(StreamError::Sql)?;
        on_row(rec).map_err(StreamError::Io)?;
        count += 1;
    }
    Ok(count)
}

// ---------------------------------------------------------------- publish history

/// 每连接发布历史上限（LRU 淘汰，收藏记录不参与淘汰）
const PUBLISH_HISTORY_MAX: i64 = 200;

/// 记录一次发布：同 (topic, qos, retain, payload) 命中则只刷新时间戳，否则插入；
/// 超过容量上限时删除最旧的未收藏记录。
pub fn insert_publish_history(
    conn: &Connection,
    connection_id: &str,
    topic: &str,
    qos: u8,
    retain: bool,
    payload: &str,
) -> Result<(), rusqlite::Error> {
    let now = now_ms();
    let matched: Option<i64> = conn
        .query_row(
            "SELECT id FROM publish_history WHERE connection_id = ?1 AND topic = ?2 AND qos = ?3 \
             AND retain = ?4 AND payload = ?5",
            params![connection_id, topic, qos as i64, retain as i64, payload],
            |r| r.get(0),
        )
        .ok();
    match matched {
        Some(id) => {
            conn.execute(
                "UPDATE publish_history SET ts = ?2 WHERE id = ?1",
                params![id, now],
            )?;
        }
        None => {
            conn.execute(
                "INSERT INTO publish_history (connection_id, topic, qos, retain, payload, ts) \
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![connection_id, topic, qos as i64, retain as i64, payload, now],
            )?;
        }
    }
    // 容量淘汰：删除超出上限的最旧未收藏记录
    conn.execute(
        "DELETE FROM publish_history WHERE connection_id = ?1 AND pinned = 0 AND id NOT IN (\
           SELECT id FROM publish_history WHERE connection_id = ?1 AND pinned = 0 \
           ORDER BY ts DESC, id DESC LIMIT ?2\
         )",
        params![connection_id, PUBLISH_HISTORY_MAX],
    )?;
    Ok(())
}

pub fn set_publish_history_pinned(conn: &Connection, id: i64, pinned: bool) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE publish_history SET pinned = ?2 WHERE id = ?1",
        params![id, pinned as i64],
    )?;
    Ok(())
}

/// 设置发布记录别名备注（空串 = 清除）
pub fn rename_publish_history(conn: &Connection, id: i64, alias: &str) -> Result<(), rusqlite::Error> {
    conn.execute("UPDATE publish_history SET alias = ?1 WHERE id = ?2", params![alias, id])?;
    Ok(())
}

/// 编辑发布记录内容（收藏的 topic/payload 可手工修订；ts 保持原值 = 最近发布时间不变）
pub fn update_publish_history_content(
    conn: &Connection,
    id: i64,
    topic: &str,
    payload: &str,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE publish_history SET topic = ?2, payload = ?3 WHERE id = ?1",
        params![id, topic, payload],
    )?;
    Ok(())
}

pub fn list_publish_history(
    conn: &Connection,
    connection_id: &str,
    limit: i64,
) -> Result<Vec<PublishRecord>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, topic, qos, retain, payload, ts, pinned, alias, group_id FROM publish_history \
         WHERE connection_id = ?1 ORDER BY ts DESC, id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![connection_id, limit], |row| {
        Ok(PublishRecord {
            id: row.get(0)?,
            topic: row.get(1)?,
            qos: row.get::<_, i64>(2)? as u8,
            retain: row.get::<_, i64>(3)? != 0,
            payload: row.get(4)?,
            ts: row.get(5)?,
            pinned: row.get::<_, i64>(6)? != 0,
            alias: row.get(7)?,
            group_id: row.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn clear_publish_history(conn: &Connection, connection_id: &str) -> Result<(), rusqlite::Error> {
    // 清空历史保留收藏
    conn.execute(
        "DELETE FROM publish_history WHERE connection_id = ?1 AND pinned = 0",
        params![connection_id],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- publish groups

pub fn list_publish_groups(conn: &Connection, connection_id: &str) -> Result<Vec<PublishGroup>, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT id, name FROM publish_groups WHERE connection_id = ?1 ORDER BY id ASC")?;
    let rows = stmt.query_map(params![connection_id], |row| {
        Ok(PublishGroup { id: row.get(0)?, name: row.get(1)? })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn create_publish_group(conn: &Connection, connection_id: &str, name: &str) -> Result<PublishGroup, rusqlite::Error> {
    conn.execute(
        "INSERT INTO publish_groups (connection_id, name, created_ts) VALUES (?1, ?2, ?3)",
        params![connection_id, name, now_ms()],
    )?;
    Ok(PublishGroup { id: conn.last_insert_rowid(), name: name.to_string() })
}

pub fn rename_publish_group(conn: &Connection, id: i64, name: &str) -> Result<(), rusqlite::Error> {
    conn.execute("UPDATE publish_groups SET name = ?1 WHERE id = ?2", params![name, id])?;
    Ok(())
}

/// 删除分组：组内记录先回到未分组收藏（保留 pinned），再删组本身
pub fn delete_publish_group(conn: &Connection, id: i64) -> Result<(), rusqlite::Error> {
    conn.execute("UPDATE publish_history SET group_id = 0 WHERE group_id = ?1", params![id])?;
    conn.execute("DELETE FROM publish_groups WHERE id = ?1", params![id])?;
    Ok(())
}

/// 整组复制：新建分组（新名由调用方传入）并把源组内所有收藏各复制一份挂到新组——
/// 内容/别名/QoS/Retain 原样，ts 取当前时间，pinned 保持 1；源组不受影响
pub fn copy_publish_group(
    conn: &Connection,
    source_group_id: i64,
    connection_id: &str,
    name: &str,
) -> Result<PublishGroup, rusqlite::Error> {
    let new_group = create_publish_group(conn, connection_id, name)?;
    conn.execute(
        "INSERT INTO publish_history (connection_id, topic, qos, retain, payload, ts, pinned, alias, group_id) \
         SELECT connection_id, topic, qos, retain, payload, ?3, 1, alias, ?2 \
         FROM publish_history WHERE group_id = ?1",
        params![source_group_id, new_group.id, now_ms()],
    )?;
    Ok(new_group)
}

/// 归组即收藏：group_id = Some(组 id) 归入指定分组，None 拖回「收藏」（未分组）；
/// 两种落点都置 pinned = 1（取消收藏走 set_publish_history_pinned，分组记忆保留）
pub fn set_publish_history_group(conn: &Connection, id: i64, group_id: Option<i64>) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE publish_history SET pinned = 1, group_id = ?2 WHERE id = ?1",
        params![id, group_id.unwrap_or(0)],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- env vars

pub fn list_env_vars(conn: &Connection) -> Result<Vec<EnvVar>, rusqlite::Error> {
    let mut stmt = conn.prepare("SELECT id, key, value FROM env_vars ORDER BY key ASC")?;
    let rows = stmt.query_map([], |row| {
        Ok(EnvVar {
            id: row.get(0)?,
            key: row.get(1)?,
            value: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// 新增环境变量（key 重复时返回 UNIQUE 约束错误，由命令层转可读提示）
pub fn insert_env_var(conn: &Connection, key: &str, value: &str) -> Result<EnvVar, rusqlite::Error> {
    conn.execute("INSERT INTO env_vars (key, value) VALUES (?1, ?2)", params![key, value])?;
    let id = conn.last_insert_rowid();
    Ok(EnvVar { id, key: key.to_string(), value: value.to_string() })
}

pub fn update_env_var(conn: &Connection, id: i64, key: &str, value: &str) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE env_vars SET key = ?2, value = ?3 WHERE id = ?1",
        params![id, key, value],
    )?;
    Ok(())
}

pub fn delete_env_var(conn: &Connection, id: i64) -> Result<(), rusqlite::Error> {
    conn.execute("DELETE FROM env_vars WHERE id = ?1", params![id])?;
    Ok(())
}

// ---------------------------------------------------------------- rules（定时发送）

/// 定时发送规则（sched_cfg 为 JSON 参数，语义见 schedule.rs）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: i64,
    pub connection_id: String,
    pub name: String,
    pub topic: String,
    pub payload: String,
    pub qos: u8,
    pub retain: bool,
    /// interval | daily | once | cron
    pub sched_kind: String,
    /// interval: {"every":30,"unit":"s|m|h","maxRuns":N?} · daily: {"times":["HH:mm:ss"]}
    /// once: {"at":<毫秒>} · cron: {"expr":"秒 分 时 日 月 周"}
    pub sched_cfg: String,
    pub enabled: bool,
    /// 引擎维护：下一次触发（None = 已停用/不再触发）
    pub next_fire_ts: Option<i64>,
    /// 已成功发送次数
    pub run_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 规则 + 最近一次运行结果（前端面板"上次结果"栏；无运行记录时三个 Option 均为 None）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInfo {
    #[serde(flatten)]
    pub rule: Rule,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_ts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_detail: Option<String>,
}

/// 新建/编辑规则的输入（校验在命令层；id None = 新建）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInput {
    #[serde(default)]
    pub id: Option<i64>,
    pub connection_id: String,
    pub name: String,
    pub topic: String,
    pub payload: String,
    pub qos: u8,
    pub retain: bool,
    pub sched_kind: String,
    pub sched_cfg: String,
    pub enabled: bool,
}

fn rule_from_row(row: &rusqlite::Row) -> rusqlite::Result<Rule> {
    Ok(Rule {
        id: row.get(0)?,
        connection_id: row.get(1)?,
        name: row.get(2)?,
        topic: row.get(3)?,
        payload: row.get(4)?,
        qos: row.get::<_, i64>(5)? as u8,
        retain: row.get::<_, i64>(6)? != 0,
        sched_kind: row.get(7)?,
        sched_cfg: row.get(8)?,
        enabled: row.get::<_, i64>(9)? != 0,
        next_fire_ts: row.get(10)?,
        run_count: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

const RULE_COLS: &str = "id, connection_id, name, topic, payload, qos, retain, sched_kind, sched_cfg, \
enabled, next_fire_ts, run_count, created_at, updated_at";

/// 引擎用：纯规则列表（不带运行记录）
pub fn list_rules(conn: &Connection, connection_id: &str) -> Result<Vec<Rule>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {RULE_COLS} FROM rules WHERE connection_id = ?1 ORDER BY created_at ASC, id ASC"
    ))?;
    let rows = stmt.query_map(params![connection_id], rule_from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_rule(conn: &Connection, id: i64) -> Result<Option<Rule>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!("SELECT {RULE_COLS} FROM rules WHERE id = ?1"))?;
    let mut rows = stmt.query_map(params![id], rule_from_row)?;
    match rows.next() {
        Some(r) => Ok(Some(r?)),
        None => Ok(None),
    }
}

/// 规则列表（含最近一次运行结果，LEFT JOIN 最新 run）
pub fn list_rule_infos(conn: &Connection, connection_id: &str) -> Result<Vec<RuleInfo>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT r.id, r.connection_id, r.name, r.topic, r.payload, r.qos, r.retain, r.sched_kind, \
                r.sched_cfg, r.enabled, r.next_fire_ts, r.run_count, r.created_at, r.updated_at, \
                rr.fire_ts, rr.status, rr.detail \
         FROM rules r \
         LEFT JOIN rule_runs rr ON rr.id = (SELECT id FROM rule_runs WHERE rule_id = r.id ORDER BY id DESC LIMIT 1) \
         WHERE r.connection_id = ?1 ORDER BY r.created_at ASC, r.id ASC",
    )?;
    let rows = stmt.query_map(params![connection_id], |row| {
        Ok(RuleInfo {
            rule: Rule {
                id: row.get(0)?,
                connection_id: row.get(1)?,
                name: row.get(2)?,
                topic: row.get(3)?,
                payload: row.get(4)?,
                qos: row.get::<_, i64>(5)? as u8,
                retain: row.get::<_, i64>(6)? != 0,
                sched_kind: row.get(7)?,
                sched_cfg: row.get(8)?,
                enabled: row.get::<_, i64>(9)? != 0,
                next_fire_ts: row.get(10)?,
                run_count: row.get(11)?,
                created_at: row.get(12)?,
                updated_at: row.get(13)?,
            },
            last_run_ts: row.get(14)?,
            last_status: row.get(15)?,
            last_detail: row.get(16)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// 新建规则（next_fire 由调用方按 enabled 与调度参数算好传入）
pub fn insert_rule(conn: &Connection, input: &RuleInput, next_fire_ts: Option<i64>) -> Result<Rule, rusqlite::Error> {
    let now = now_ms();
    conn.execute(
        "INSERT INTO rules (connection_id, name, topic, payload, qos, retain, sched_kind, sched_cfg, enabled, next_fire_ts, run_count, created_at, updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0,?11,?12)",
        params![
            input.connection_id,
            input.name,
            input.topic,
            input.payload,
            input.qos as i64,
            input.retain as i64,
            input.sched_kind,
            input.sched_cfg,
            input.enabled as i64,
            next_fire_ts,
            now,
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    Ok(Rule {
        id,
        connection_id: input.connection_id.clone(),
        name: input.name.clone(),
        topic: input.topic.clone(),
        payload: input.payload.clone(),
        qos: input.qos,
        retain: input.retain,
        sched_kind: input.sched_kind.clone(),
        sched_cfg: input.sched_cfg.clone(),
        enabled: input.enabled,
        next_fire_ts,
        run_count: 0,
        created_at: now,
        updated_at: now,
    })
}

/// 更新规则（全量覆盖调度与内容字段；next_fire 由调用方重算）
pub fn update_rule(conn: &Connection, id: i64, input: &RuleInput, next_fire_ts: Option<i64>) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE rules SET name=?2, topic=?3, payload=?4, qos=?5, retain=?6, sched_kind=?7, sched_cfg=?8, \
         enabled=?9, next_fire_ts=?10, updated_at=?11 WHERE id=?1",
        params![
            id,
            input.name,
            input.topic,
            input.payload,
            input.qos as i64,
            input.retain as i64,
            input.sched_kind,
            input.sched_cfg,
            input.enabled as i64,
            next_fire_ts,
            now_ms(),
        ],
    )?;
    Ok(())
}

pub fn delete_rule(conn: &Connection, id: i64) -> Result<(), rusqlite::Error> {
    conn.execute("DELETE FROM rule_runs WHERE rule_id = ?1", params![id])?;
    conn.execute("DELETE FROM rules WHERE id = ?1", params![id])?;
    Ok(())
}

/// 启停规则（next_fire 由调用方重算：启用 = 下一次触发，停用 = NULL）
pub fn set_rule_enabled(conn: &Connection, id: i64, enabled: bool, next_fire_ts: Option<i64>) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE rules SET enabled = ?2, next_fire_ts = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, enabled as i64, next_fire_ts, now_ms()],
    )?;
    Ok(())
}

/// 引擎触发后回写：刷新 next_fire、累计成功次数
pub fn touch_rule_fired(conn: &Connection, id: i64, next_fire_ts: Option<i64>) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE rules SET next_fire_ts = ?2, run_count = run_count + 1, updated_at = ?3 WHERE id = ?1",
        params![id, next_fire_ts, now_ms()],
    )?;
    Ok(())
}

/// 仅推进 next_fire 不计成功次数（失败/跳过后防紧循环）
pub fn touch_rule_next_fire(conn: &Connection, id: i64, next_fire_ts: Option<i64>) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE rules SET next_fire_ts = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, next_fire_ts, now_ms()],
    )?;
    Ok(())
}

pub fn insert_rule_run(conn: &Connection, rule_id: i64, fire_ts: i64, status: &str, detail: &str) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO rule_runs (rule_id, fire_ts, status, detail) VALUES (?1,?2,?3,?4)",
        params![rule_id, fire_ts, status, detail],
    )?;
    Ok(())
}

/// 连接上线时结算断线期间过期的启用规则：各补一条 skipped 并把 next_fire 推进到未来。
/// 返回结算的规则数。
pub fn mark_stale_rules_skipped(conn: &Connection, connection_id: &str, now: i64) -> Result<usize, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, sched_kind, sched_cfg FROM rules WHERE connection_id = ?1 AND enabled = 1 \
         AND next_fire_ts IS NOT NULL AND next_fire_ts <= ?2",
    )?;
    let stale: Vec<(i64, String, String)> = stmt
        .query_map(params![connection_id, now], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut n = 0;
    for (id, kind, cfg) in stale {
        insert_rule_run(conn, id, now, "skipped", "connection offline")?;
        let next = crate::schedule::next_fire_ts(&kind, &cfg, now);
        touch_rule_next_fire(conn, id, next)?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        register_topic_match(&conn).unwrap();
        conn.execute_batch(SCHEMA_LATEST).unwrap();
        conn
    }

    fn msg(topic: &str, payload: &str, ts: i64) -> MessageRecord {
        MessageRecord {
            id: 0,
            connection_id: "c1".into(),
            direction: 0,
            topic: topic.into(),
            qos: 0,
            retain: false,
            payload: payload.into(),
            payload_binary: false,
            ts,
            origin: 0,
        }
    }

    #[test]
    fn subscription_alias_roundtrip() {
        let conn = memory_db();
        let sub = add_subscription(&conn, "c1", "sensor/#", 1).unwrap();
        assert_eq!(sub.alias, "");
        rename_subscription(&conn, &sub.id, "温度").unwrap();
        let subs = list_subscriptions(&conn, "c1").unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].alias, "温度");
        // 空串 = 清除别名
        rename_subscription(&conn, &sub.id, "").unwrap();
        assert_eq!(list_subscriptions(&conn, "c1").unwrap()[0].alias, "");
    }

    #[test]
    fn migrate_v7_chain_adds_alias() {
        let conn = Connection::open_in_memory().unwrap();
        register_topic_match(&conn).unwrap();
        // v7 形态：subscriptions 尚无 alias 列；publish_history 尚无 alias 列（后续 v9 迁移要动它）
        conn.execute_batch(
            r#"
            CREATE TABLE subscriptions (
              id TEXT PRIMARY KEY,
              connection_id TEXT NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              color TEXT NOT NULL DEFAULT '',
              created_at INTEGER NOT NULL,
              active INTEGER NOT NULL DEFAULT 1
            );
            INSERT INTO subscriptions (id, connection_id, topic, qos, created_at, active)
              VALUES ('s1', 'c1', 'a/#', 1, 1, 1);
            CREATE TABLE publish_history (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              ts INTEGER NOT NULL,
              pinned INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE messages (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              direction INTEGER NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              payload_binary INTEGER NOT NULL DEFAULT 0,
              ts INTEGER NOT NULL
            );
            PRAGMA user_version = 7;
            "#,
        )
        .unwrap();
        migrate(&conn).unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 11);
        let subs = list_subscriptions(&conn, "c1").unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].topic, "a/#");
        assert_eq!(subs[0].alias, "");
    }

    #[test]
    fn publish_history_alias_roundtrip() {
        let conn = memory_db();
        insert_publish_history(&conn, "c1", "a/b", 0, false, "hello").unwrap();
        let rec = &list_publish_history(&conn, "c1", 10).unwrap()[0];
        assert_eq!(rec.alias, "");
        // 同内容重发只刷新 ts，别名保留
        insert_publish_history(&conn, "c1", "a/b", 0, false, "hello").unwrap();
        rename_publish_history(&conn, rec.id, "温度上报").unwrap();
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].alias, "温度上报");
        // 空串 = 清除别名
        rename_publish_history(&conn, rec.id, "").unwrap();
        assert_eq!(list_publish_history(&conn, "c1", 10).unwrap()[0].alias, "");
    }

    #[test]
    fn publish_history_edit_content() {
        let conn = memory_db();
        insert_publish_history(&conn, "c1", "a/b", 1, true, "hello").unwrap();
        let rec = &list_publish_history(&conn, "c1", 10).unwrap()[0];
        // 手工修订 topic/payload；qos/retain/别名不变
        rename_publish_history(&conn, rec.id, "模板").unwrap();
        update_publish_history_content(&conn, rec.id, "dev/1/cmd", r#"{"on":true}"#).unwrap();
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].topic, "dev/1/cmd");
        assert_eq!(recs[0].payload, r#"{"on":true}"#);
        assert_eq!(recs[0].qos, 1);
        assert!(recs[0].retain);
        assert_eq!(recs[0].alias, "模板");
        // 编辑后行内容已变：原内容再发布判重不再命中，产生新行；编辑后内容再发布则命中编辑行
        insert_publish_history(&conn, "c1", "a/b", 1, true, "hello").unwrap();
        assert_eq!(list_publish_history(&conn, "c1", 10).unwrap().len(), 2);
        insert_publish_history(&conn, "c1", "dev/1/cmd", 1, true, r#"{"on":true}"#).unwrap();
        assert_eq!(list_publish_history(&conn, "c1", 10).unwrap().len(), 2);
    }

    #[test]
    fn migrate_v8_to_v9_adds_alias_and_env_vars() {
        let conn = Connection::open_in_memory().unwrap();
        register_topic_match(&conn).unwrap();
        // v8 形态：publish_history 尚无 alias 列、env_vars 尚未建表
        conn.execute_batch(
            r#"
            CREATE TABLE publish_history (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              ts INTEGER NOT NULL,
              pinned INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO publish_history (connection_id, topic, qos, retain, payload, ts, pinned)
              VALUES ('c1', 'a/b', 0, 0, 'x', 1, 0);
            CREATE TABLE messages (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              direction INTEGER NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              payload_binary INTEGER NOT NULL DEFAULT 0,
              ts INTEGER NOT NULL
            );
            PRAGMA user_version = 8;
            "#,
        )
        .unwrap();
        migrate(&conn).unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 11);
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].topic, "a/b");
        assert_eq!(recs[0].alias, "");
        // env_vars 表可用
        let v = insert_env_var(&conn, "DEVICE_ID", "dev-01").unwrap();
        let vars = list_env_vars(&conn).unwrap();
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0].key, "DEVICE_ID");
        assert_eq!(vars[0].value, "dev-01");
        update_env_var(&conn, v.id, "DEVICE_ID", "dev-02").unwrap();
        assert_eq!(list_env_vars(&conn).unwrap()[0].value, "dev-02");
        delete_env_var(&conn, v.id).unwrap();
        assert!(list_env_vars(&conn).unwrap().is_empty());
    }

    #[test]
    fn env_var_rejects_duplicate_key() {
        let conn = memory_db();
        insert_env_var(&conn, "K", "1").unwrap();
        assert!(insert_env_var(&conn, "K", "2").is_err());
        let vars = list_env_vars(&conn).unwrap();
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0].value, "1");
    }

    #[test]
    fn migrate_v10_to_v11_adds_publish_groups() {
        let conn = Connection::open_in_memory().unwrap();
        register_topic_match(&conn).unwrap();
        // v10 形态：publish_history 尚无 group_id 列、publish_groups 尚未建表
        conn.execute_batch(
            r#"
            CREATE TABLE publish_history (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              ts INTEGER NOT NULL,
              pinned INTEGER NOT NULL DEFAULT 0,
              alias TEXT NOT NULL DEFAULT ''
            );
            INSERT INTO publish_history (connection_id, topic, qos, retain, payload, ts, pinned, alias)
              VALUES ('c1', 'a/b', 0, 0, 'x', 1, 1, '');
            PRAGMA user_version = 10;
            "#,
        )
        .unwrap();
        migrate(&conn).unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 11);
        // 存量收藏 group_id 回填 0 且可正常读出
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert_eq!(recs.len(), 1);
        assert!(recs[0].pinned);
        assert_eq!(recs[0].group_id, 0);
        // 拖入分组 = 收藏 + 归组
        let g = create_publish_group(&conn, "c1", "告警").unwrap();
        set_publish_history_group(&conn, recs[0].id, Some(g.id)).unwrap();
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert!(recs[0].pinned);
        assert_eq!(recs[0].group_id, g.id);
        assert_eq!(list_publish_groups(&conn, "c1").unwrap().len(), 1);
        // 拖回「收藏」= 取消分组、保留收藏
        set_publish_history_group(&conn, recs[0].id, None).unwrap();
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert!(recs[0].pinned);
        assert_eq!(recs[0].group_id, 0);
        // 分组改名；删组后记录回到未分组收藏（pinned 保留）
        rename_publish_group(&conn, g.id, "告警-改").unwrap();
        assert_eq!(list_publish_groups(&conn, "c1").unwrap()[0].name, "告警-改");
        set_publish_history_group(&conn, recs[0].id, Some(g.id)).unwrap();
        delete_publish_group(&conn, g.id).unwrap();
        assert!(list_publish_groups(&conn, "c1").unwrap().is_empty());
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        assert!(recs[0].pinned);
        assert_eq!(recs[0].group_id, 0);
    }

    #[test]
    fn publish_group_copy_roundtrip() {
        let conn = memory_db();
        insert_publish_history(&conn, "c1", "a/1", 0, false, "p1").unwrap();
        insert_publish_history(&conn, "c1", "a/2", 1, true, "p2").unwrap();
        let recs = list_publish_history(&conn, "c1", 10).unwrap();
        let g = create_publish_group(&conn, "c1", "告警").unwrap();
        set_publish_history_group(&conn, recs[0].id, Some(g.id)).unwrap();
        set_publish_history_group(&conn, recs[1].id, Some(g.id)).unwrap();
        rename_publish_history(&conn, recs[1].id, "备注").unwrap();
        // 整组复制：副本组 2 条记录，内容/别名/QoS/Retain 原样、pinned 保持、新 id
        let g2 = copy_publish_group(&conn, g.id, "c1", "告警 副本").unwrap();
        assert_ne!(g2.id, g.id);
        assert_eq!(g2.name, "告警 副本");
        let all = list_publish_history(&conn, "c1", 10).unwrap();
        assert_eq!(all.len(), 4);
        let src: Vec<_> = all.iter().filter(|r| r.group_id == g.id).collect();
        let dst: Vec<_> = all.iter().filter(|r| r.group_id == g2.id).collect();
        assert_eq!(src.len(), 2);
        assert_eq!(dst.len(), 2);
        for d in &dst {
            assert!(d.pinned);
            let s = src
                .iter()
                .find(|s| s.topic == d.topic && s.payload == d.payload)
                .expect("副本应能在源组找到同内容记录");
            assert_eq!(s.alias, d.alias);
            assert_eq!(s.qos, d.qos);
            assert_eq!(s.retain, d.retain);
            assert_ne!(s.id, d.id);
        }
        // 源组不受影响；分组表两条
        assert_eq!(list_publish_groups(&conn, "c1").unwrap().len(), 2);
    }

    fn rule_input(name: &str) -> RuleInput {
        RuleInput {
            id: None,
            connection_id: "c1".into(),
            name: name.into(),
            topic: "thing/dev1/temp".into(),
            payload: "{}".into(),
            qos: 0,
            retain: false,
            sched_kind: crate::schedule::KIND_INTERVAL.into(),
            sched_cfg: r#"{"every":30,"unit":"s"}"#.into(),
            enabled: true,
        }
    }

    #[test]
    fn migrate_v9_to_v10_adds_rules_and_origin() {
        let conn = Connection::open_in_memory().unwrap();
        register_topic_match(&conn).unwrap();
        // v9 形态：messages 尚无 origin 列，rules/rule_runs 未建表；publish_history 已有 alias 列（后续 v11 迁移要动它）
        conn.execute_batch(
            r#"
            CREATE TABLE messages (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              direction INTEGER NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              payload_binary INTEGER NOT NULL DEFAULT 0,
              ts INTEGER NOT NULL
            );
            INSERT INTO messages (connection_id, direction, topic, payload, ts)
              VALUES ('c1', 0, 'a/b', 'x', 1);
            CREATE TABLE publish_history (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              connection_id TEXT NOT NULL,
              topic TEXT NOT NULL,
              qos INTEGER NOT NULL DEFAULT 0,
              retain INTEGER NOT NULL DEFAULT 0,
              payload TEXT NOT NULL DEFAULT '',
              ts INTEGER NOT NULL,
              pinned INTEGER NOT NULL DEFAULT 0,
              alias TEXT NOT NULL DEFAULT ''
            );
            PRAGMA user_version = 9;
            "#,
        )
        .unwrap();
        migrate(&conn).unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 11);
        // 存量消息 origin 回填 0 且可正常读出
        let msgs = list_messages(&conn, "c1", None, 10).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].origin, 0);
        // rules 表可用
        let r = insert_rule(&conn, &rule_input("t"), Some(123)).unwrap();
        assert_eq!(r.run_count, 0);
        let infos = list_rule_infos(&conn, "c1").unwrap();
        assert_eq!(infos.len(), 1);
        assert!(infos[0].last_run_ts.is_none());
    }

    #[test]
    fn rules_crud_and_runs() {
        let conn = memory_db();
        let r = insert_rule(&conn, &rule_input("温度上报"), Some(1000)).unwrap();
        // 触发回写：run_count+1、next_fire 推进、最近 run 出现在列表
        insert_rule_run(&conn, r.id, 1100, "ok", "").unwrap();
        touch_rule_fired(&conn, r.id, Some(3000)).unwrap();
        let infos = list_rule_infos(&conn, "c1").unwrap();
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].rule.run_count, 1);
        assert_eq!(infos[0].rule.next_fire_ts, Some(3000));
        assert_eq!(infos[0].last_status.as_deref(), Some("ok"));
        assert_eq!(infos[0].last_run_ts, Some(1100));
        // 失败/跳过只推进不计次
        insert_rule_run(&conn, r.id, 1200, "skipped", "connection offline").unwrap();
        touch_rule_next_fire(&conn, r.id, Some(5000)).unwrap();
        let infos = list_rule_infos(&conn, "c1").unwrap();
        assert_eq!(infos[0].rule.run_count, 1);
        assert_eq!(infos[0].last_status.as_deref(), Some("skipped"));
        // 启停：停用后 next_fire 清空
        set_rule_enabled(&conn, r.id, false, None).unwrap();
        let rule = get_rule(&conn, r.id).unwrap().unwrap();
        assert!(!rule.enabled);
        assert_eq!(rule.next_fire_ts, None);
        // 断线结算：next_fire 过期的启用规则补 skipped 并推进
        set_rule_enabled(&conn, r.id, true, Some(500)).unwrap();
        let n = mark_stale_rules_skipped(&conn, "c1", 10_000).unwrap();
        assert_eq!(n, 1);
        let rule = get_rule(&conn, r.id).unwrap().unwrap();
        assert!(rule.next_fire_ts.unwrap() > 10_000);
        // 编辑与删除
        update_rule(&conn, r.id, &rule_input("改名"), Some(7000)).unwrap();
        assert_eq!(get_rule(&conn, r.id).unwrap().unwrap().name, "改名");
        delete_rule(&conn, r.id).unwrap();
        assert!(get_rule(&conn, r.id).unwrap().is_none());
        assert!(list_rule_infos(&conn, "c1").unwrap().is_empty());
    }

    #[test]
    fn topic_match_semantics() {
        assert!(topic_match("", "a/b"));
        assert!(topic_match("#", "a/b/c"));
        assert!(topic_match("a/#", "a/b/c"));
        assert!(topic_match("a/+/c", "a/b/c"));
        assert!(!topic_match("a/+/c", "a/b/d"));
        // + 恰好匹配一层，不跨层、不缺层
        assert!(topic_match("a/+", "a/b"));
        assert!(!topic_match("a/+", "a"));
        assert!(!topic_match("a/+", "a/b/c"));
        // 精确层级数
        assert!(topic_match("a/b", "a/b"));
        assert!(!topic_match("a/b", "a/b/c"));
    }

    #[test]
    fn search_conditions_and_escaping() {
        let conn = memory_db();
        let mut batch = vec![
            msg("sensor/temp", r#"{"v": 1}"#, 100),
            msg("sensor/hum", "50%", 101),
            msg("alert/temp", "over_heat", 102),
        ];
        insert_messages(&conn, &mut batch).unwrap();

        // topic 子串
        let f = MessageFilter::new("c1".into(), None, Some("sensor".into()), None);
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 2);

        // topic 与 payload 条件 AND
        let f = MessageFilter::new("c1".into(), None, Some("sensor".into()), Some("50".into()));
        let page = search_messages(&conn, &f, None, 10).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].topic, "sensor/hum");

        // chip 通配符走 topic_match：+/temp 命中两个连接的两条 temp
        let f = MessageFilter::new("c1".into(), Some("+/temp".into()), None, None);
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 2);

        // LIKE 通配符按字面匹配：50% 只命中字面含 "50%" 的行
        let f = MessageFilter::new("c1".into(), None, None, Some("50%".into()));
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 1);

        // ASCII 不区分大小写
        let f = MessageFilter::new("c1".into(), None, None, Some("OVER_HEAT".into()));
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 1);

        // 游标分页：total 不受 before 影响
        let f = MessageFilter::new("c1".into(), None, None, None);
        let page = search_messages(&conn, &f, Some(101), 10).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].topic, "sensor/temp");
    }

    #[test]
    fn stream_messages_asc_order() {
        let conn = memory_db();
        let mut batch = vec![msg("a", "1", 100), msg("b", "2", 101), msg("c", "3", 102)];
        insert_messages(&conn, &mut batch).unwrap();
        let f = MessageFilter::new("c1".into(), None, None, None);
        let mut topics = Vec::new();
        let n = stream_messages(&conn, &f, &mut |r| {
            topics.push(r.topic.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(n, 3);
        // 导出顺序：最旧在上、最新在下
        assert_eq!(topics, vec!["a", "b", "c"]);
    }

    #[test]
    fn search_time_range() {
        let conn = memory_db();
        let mut batch = vec![
            msg("a", "1", 100),
            msg("b", "2", 200),
            msg("c", "3", 300),
        ];
        insert_messages(&conn, &mut batch).unwrap();

        // 双端均含：[100, 200] 命中 a、b
        let f = MessageFilter::new("c1".into(), None, None, None).with_time_range(Some(100), Some(200));
        let page = search_messages(&conn, &f, None, 10).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items.len(), 2);

        // 仅开始：>= 250 命中 c
        let f = MessageFilter::new("c1".into(), None, None, None).with_time_range(Some(250), None);
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 1);

        // 仅结束：<= 150 命中 a
        let f = MessageFilter::new("c1".into(), None, None, None).with_time_range(None, Some(150));
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 1);

        // 时间与其它条件 AND
        let f = MessageFilter::new("c1".into(), None, None, Some("3".into())).with_time_range(Some(250), None);
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 1);
        let f = MessageFilter::new("c1".into(), None, None, Some("1".into())).with_time_range(Some(250), None);
        assert_eq!(search_messages(&conn, &f, None, 10).unwrap().total, 0);

        // 时间范围同样作用于导出流
        let f = MessageFilter::new("c1".into(), None, None, None).with_time_range(Some(150), Some(250));
        let mut topics = Vec::new();
        let n = stream_messages(&conn, &f, &mut |r| {
            topics.push(r.topic.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(topics, vec!["b"]);
    }
}
