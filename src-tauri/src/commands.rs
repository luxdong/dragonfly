//! Tauri 命令层：前端 `invoke()` 的全部入口

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{
    self, ConnectionInput, ConnectionProfile, Db, MessageRecord, PublishRecord, Subscription,
};
use crate::mqtt_manager::{ConnCmd, ConnRequest, MqttManager};
use crate::settings::{self, AppSettings, SettingsPatch};

fn lock_db<'a>(db: &'a State<'a, Db>) -> std::sync::MutexGuard<'a, rusqlite::Connection> {
    db.0.lock().unwrap()
}

// ---------------------------------------------------------------- connections

#[tauri::command]
pub fn connection_list(db: State<Db>) -> Result<Vec<ConnectionProfile>, String> {
    db::list_connections(&lock_db(&db)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn connection_save(db: State<Db>, input: ConnectionInput) -> Result<ConnectionProfile, String> {
    db::save_connection(&lock_db(&db), input).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn connection_delete(
    app: tauri::AppHandle,
    mgr: State<'_, MqttManager>,
    id: String,
) -> Result<(), String> {
    use tauri::Manager;
    if mgr.is_running(&id) {
        let _ = mgr.send(&id, ConnCmd::Disconnect).await;
    }
    // 级联删除消息/订阅/历史：大库上可能扫数十万行，放 spawn_blocking
    tokio::task::spawn_blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        db::delete_connection(&conn, &id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- subscriptions

#[tauri::command]
pub fn subscription_list(db: State<Db>, connection_id: String) -> Result<Vec<Subscription>, String> {
    db::list_subscriptions(&lock_db(&db), &connection_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn subscription_add(db: State<Db>, connection_id: String, topic: String, qos: u8) -> Result<Subscription, String> {
    if topic.trim().is_empty() {
        return Err("topic is required".into());
    }
    db::add_subscription(&lock_db(&db), &connection_id, topic.trim(), qos).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn subscription_set_active(db: State<Db>, id: String, active: bool, qos: Option<u8>) -> Result<(), String> {
    db::set_subscription_active(&lock_db(&db), &id, active, qos).map_err(|e| e.to_string())
}

/// 设置订阅别名备注（空串 = 清除别名）
#[tauri::command]
pub fn subscription_rename(db: State<Db>, id: String, alias: String) -> Result<(), String> {
    let alias = alias.trim();
    if alias.chars().count() > 100 {
        return Err("alias is too long (max 100 characters)".into());
    }
    db::rename_subscription(&lock_db(&db), &id, alias).map_err(|e| e.to_string())
}

/// 彻底删除订阅记录（仅历史记录提供入口；若仍在订阅需先退订）
#[tauri::command]
pub fn subscription_delete(db: State<Db>, id: String) -> Result<(), String> {
    db::delete_subscription(&lock_db(&db), &id).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- runtime

#[tauri::command]
pub async fn connect(
    db: State<'_, Db>,
    mgr: State<'_, MqttManager>,
    id: String,
) -> Result<(), String> {
    let (profile, subs) = {
        let conn = lock_db(&db);
        let profile = db::get_connection(&conn, &id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "connection not found".to_string())?;
        // 历史记录（active=0）只是留档，不参与自动重订阅
        let subs = db::list_subscriptions(&conn, &id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|s| s.active)
            .collect();
        (profile, subs)
    };
    mgr.connect(profile, subs).await
}

#[tauri::command]
pub async fn disconnect(mgr: State<'_, MqttManager>, id: String) -> Result<(), String> {
    if !mgr.is_running(&id) {
        return Ok(());
    }
    mgr.send(&id, ConnCmd::Disconnect).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishInput {
    pub connection_id: String,
    pub topic: String,
    pub qos: u8,
    pub retain: bool,
    pub payload: String,
}

/// 已连接状态下在线添加订阅（同时由调用方负责持久化）
#[tauri::command]
pub async fn subscribe_live(
    mgr: State<'_, MqttManager>,
    connection_id: String,
    topic: String,
    qos: u8,
) -> Result<(), String> {
    mgr.request(&connection_id, ConnRequest::Subscribe { topic, qos }).await
}

/// 已连接状态下在线退订
#[tauri::command]
pub async fn unsubscribe_live(
    mgr: State<'_, MqttManager>,
    connection_id: String,
    topic: String,
) -> Result<(), String> {
    mgr.request(&connection_id, ConnRequest::Unsubscribe { topic }).await
}

#[tauri::command]
pub async fn publish(db: State<'_, Db>, mgr: State<'_, MqttManager>, input: PublishInput) -> Result<(), String> {
    if input.topic.trim().is_empty() {
        return Err("topic is required".into());
    }
    let topic = input.topic.trim().to_string();
    // MQTT 规范禁止 PUBLISH 携带通配符（MQTT-3.3.2-2），broker 收到会直接断开连接
    if topic.contains('+') || topic.contains('#') {
        return Err("publish topic must not contain wildcard characters ('+' or '#')".into());
    }
    mgr.request(
        &input.connection_id,
        ConnRequest::Publish {
            topic: topic.clone(),
            qos: input.qos,
            retain: input.retain,
            payload: input.payload.clone().into_bytes(),
        },
    )
    .await?;
    // 记录发布历史（LRU 去重，独立于消息表）
    db::insert_publish_history(&lock_db(&db), &input.connection_id, &topic, input.qos, input.retain, &input.payload)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn publish_history_list(
    db: State<Db>,
    connection_id: String,
    limit: Option<i64>,
) -> Result<Vec<PublishRecord>, String> {
    db::list_publish_history(&lock_db(&db), &connection_id, limit.unwrap_or(50))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn publish_history_set_pinned(db: State<Db>, id: i64, pinned: bool) -> Result<(), String> {
    db::set_publish_history_pinned(&lock_db(&db), id, pinned).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn publish_history_clear(db: State<Db>, connection_id: String) -> Result<(), String> {
    db::clear_publish_history(&lock_db(&db), &connection_id).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- messages

#[tauri::command]
pub fn message_list(
    db: State<Db>,
    connection_id: String,
    before: Option<i64>,
    limit: Option<i64>,
) -> Result<Vec<MessageRecord>, String> {
    // 按 ts DESC 查询，前端反转后即为时间正序
    db::list_messages(&lock_db(&db), &connection_id, before, limit.unwrap_or(200))
        .map_err(|e| e.to_string())
}

/// 清空消息：大库上是数十万行的 DELETE，放 spawn_blocking 避免卡主线程
#[tauri::command]
pub async fn message_clear(app: tauri::AppHandle, connection_id: String) -> Result<(), String> {
    use tauri::Manager;
    tokio::task::spawn_blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        db::clear_messages(&conn, &connection_id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 条件查询消息（前端筛选态的数据源）：chip 通配符 + topic/payload 子串 + 时间范围，条件间 AND。
/// 大库上可能扫数十万行，必须放 spawn_blocking：同步命令跑在主线程，会把整个界面卡住。
#[tauri::command]
pub async fn message_search(
    app: tauri::AppHandle,
    connection_id: String,
    topic_pattern: Option<String>,
    topic_like: Option<String>,
    payload_like: Option<String>,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
) -> Result<db::MessageSearchPage, String> {
    use tauri::Manager;
    if connection_id.is_empty() {
        return Err("connection_id is required".into());
    }
    let filter = db::MessageFilter::new(connection_id, topic_pattern, topic_like, payload_like)
        .with_time_range(from_ts, to_ts);
    tokio::task::spawn_blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        db::search_messages(&conn, &filter, before, limit.unwrap_or(200)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- export

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub path: String,
    pub count: u64,
}

/// 导出文件中的一行记录（字段布局与界面展示一致）
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportRow<'a> {
    time: String,
    ts_ms: i64,
    topic: &'a str,
    qos: u8,
    retain: bool,
    direction: u8,
    payload: &'a str,
    payload_binary: bool,
}

/// Unix 毫秒 → ISO8601 本地时区字符串（含毫秒与偏移量）
fn iso_local_time(ts_ms: i64) -> String {
    let utc = chrono::DateTime::from_timestamp_millis(ts_ms).unwrap_or_else(chrono::Utc::now);
    utc.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Millis, false)
}

/// 文件名清洗：Windows 非法字符替换为 '-'，空名回退
fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "connection".into()
    } else {
        trimmed.to_string()
    }
}

/// CSV 字段：全程引号包裹并转义内部引号（RFC4180）
fn csv_field(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// 按当前筛选条件导出消息到文件。
/// 保存对话框（rfd）在 Rust 侧弹出，查询与写盘均在 spawn_blocking 内流式完成，
/// 消息数据不经过 IPC。用户取消对话框时返回 Ok(None)。
#[tauri::command]
pub async fn export_messages(
    app: tauri::AppHandle,
    connection_id: String,
    topic_pattern: Option<String>,
    topic_like: Option<String>,
    payload_like: Option<String>,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    format: String,
) -> Result<Option<ExportResult>, String> {
    if connection_id.is_empty() {
        return Err("connection_id is required".into());
    }
    let ext = match format.as_str() {
        "jsonl" => "jsonl",
        "json" => "json",
        "csv" => "csv",
        _ => return Err("unsupported export format".into()),
    };
    tokio::task::spawn_blocking(move || {
        export_messages_blocking(
            &app,
            &connection_id,
            topic_pattern,
            topic_like,
            payload_like,
            from_ts,
            to_ts,
            ext,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

fn export_messages_blocking(
    app: &tauri::AppHandle,
    connection_id: &str,
    topic_pattern: Option<String>,
    topic_like: Option<String>,
    payload_like: Option<String>,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    ext: &'static str,
) -> Result<Option<ExportResult>, String> {
    use std::io::Write;
    use tauri::Manager;

    let filter = db::MessageFilter::new(connection_id.to_string(), topic_pattern, topic_like, payload_like)
        .with_time_range(from_ts, to_ts);

    // 连接名用于默认文件名
    let conn_name = {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        db::get_connection(&conn, connection_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "connection not found".to_string())?
            .name
    };

    let filter_desc = match ext {
        "jsonl" => "JSON Lines",
        "json" => "JSON",
        _ => "CSV",
    };
    let default_name = format!(
        "dragonfly-{}-{}.{}",
        sanitize_filename(&conn_name),
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        ext
    );

    let Some(path) = rfd::FileDialog::new()
        .set_title("Export messages")
        .set_file_name(&default_name)
        .add_filter(filter_desc, &[ext])
        .save_file()
    else {
        return Ok(None);
    };
    let path = if path.extension().is_none() {
        path.with_extension(ext)
    } else {
        path
    };

    let count = {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        let mut w = std::io::BufWriter::new(file);
        let is_json_array = ext == "json";
        if is_json_array {
            w.write_all(b"[\n").map_err(|e| e.to_string())?;
        }
        if ext == "csv" {
            w.write_all(b"time,tsMs,topic,qos,retain,direction,payload,payloadBinary\n")
                .map_err(|e| e.to_string())?;
        }
        let mut first = true;
        let count = db::stream_messages(&conn, &filter, &mut |rec| {
            let row = ExportRow {
                time: iso_local_time(rec.ts),
                ts_ms: rec.ts,
                topic: &rec.topic,
                qos: rec.qos,
                retain: rec.retain,
                direction: rec.direction,
                payload: &rec.payload,
                payload_binary: rec.payload_binary,
            };
            if is_json_array && !first {
                w.write_all(b",\n")?;
            }
            first = false;
            if ext == "csv" {
                let line = format!(
                    "{},{},{},{},{},{},{},{}\n",
                    csv_field(&row.time),
                    row.ts_ms,
                    csv_field(row.topic),
                    row.qos,
                    row.retain,
                    row.direction,
                    csv_field(row.payload),
                    row.payload_binary
                );
                w.write_all(line.as_bytes())?;
            } else {
                let line = serde_json::to_string(&row).map_err(std::io::Error::other)?;
                w.write_all(line.as_bytes())?;
                w.write_all(b"\n")?;
            }
            Ok(())
        });
        match count {
            Ok(n) => {
                if is_json_array {
                    w.write_all(b"\n]\n").map_err(|e| e.to_string())?;
                }
                w.flush().map_err(|e| e.to_string())?;
                n
            }
            Err(e) => {
                // 导出失败清理半截文件
                drop(w);
                let _ = std::fs::remove_file(&path);
                return Err(e.to_string());
            }
        }
    };
    Ok(Some(ExportResult { path: path.to_string_lossy().to_string(), count }))
}

// ---------------------------------------------------------------- certificate files

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertPick {
    /// 文件名（仅用于界面展示）
    pub name: String,
    /// PEM 文本内容，存入数据库
    pub content: String,
}

/// 弹出系统文件选择框，读取证书文件内容（CA / 客户端证书 / 客户端私钥共用）
#[tauri::command]
pub async fn pick_cert_file() -> Result<Option<CertPick>, String> {
    tokio::task::spawn_blocking(|| {
        let picked = rfd::FileDialog::new()
            .set_title("Select certificate file")
            .add_filter("Certificate / Key (PEM)", &["pem", "crt", "cer", "key", "txt"])
            .add_filter("All files", &["*"])
            .pick_file();
        match picked {
            Some(path) => {
                let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "certificate".into());
                Ok(Some(CertPick { name, content }))
            }
            None => Ok(None),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- settings

#[tauri::command]
pub fn settings_get(db: State<Db>) -> Result<AppSettings, String> {
    Ok(settings::get(&lock_db(&db)))
}

#[tauri::command]
pub fn settings_set(db: State<Db>, patch: SettingsPatch) -> Result<AppSettings, String> {
    Ok(settings::set(&lock_db(&db), patch))
}
