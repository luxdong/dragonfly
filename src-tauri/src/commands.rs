//! Tauri 命令层：前端 `invoke()` 的全部入口

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{
    self, ConnectionInput, ConnectionProfile, Db, EnvVar, MessageRecord, PublishGroup, PublishRecord,
    RuleInfo, RuleInput, Subscription,
};
use crate::mqtt_manager::{ConnCmd, ConnRequest, MqttManager};
use crate::schedule;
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
    /// 发布历史落库用的模板原文（动态值替换场景）：None = 落实际值。
    /// 实际发送用 topic/payload，历史存模板可使同模板重复发布只占一条历史
    #[serde(default)]
    pub history_topic: Option<String>,
    #[serde(default)]
    pub history_payload: Option<String>,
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
    // 记录发布历史（LRU 去重，独立于消息表）；动态值场景落模板原文而非实际发送值
    let history_topic = input.history_topic.as_deref().unwrap_or(&topic);
    let history_payload = input.history_payload.as_deref().unwrap_or(&input.payload);
    db::insert_publish_history(&lock_db(&db), &input.connection_id, history_topic.trim(), input.qos, input.retain, history_payload)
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

/// 设置发布记录别名备注（空串 = 清除别名）
#[tauri::command]
pub fn publish_history_rename(db: State<Db>, id: i64, alias: String) -> Result<(), String> {
    let alias = alias.trim();
    if alias.chars().count() > 100 {
        return Err("alias is too long (max 100 characters)".into());
    }
    db::rename_publish_history(&lock_db(&db), id, alias).map_err(|e| e.to_string())
}

/// 编辑发布记录内容（收藏的 topic/payload 手工修订；校验与 publish 一致：topic 非空且禁通配符）
#[tauri::command]
pub fn publish_history_edit(db: State<Db>, id: i64, topic: String, payload: String) -> Result<(), String> {
    let topic = topic.trim();
    if topic.is_empty() {
        return Err("topic is required".into());
    }
    // MQTT 规范禁止 PUBLISH 携带通配符（MQTT-3.3.2-2），编辑入口与发布入口保持同一约束
    if topic.contains('+') || topic.contains('#') {
        return Err("publish topic must not contain wildcard characters ('+' or '#')".into());
    }
    db::update_publish_history_content(&lock_db(&db), id, topic, &payload).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn publish_history_clear(db: State<Db>, connection_id: String) -> Result<(), String> {
    db::clear_publish_history(&lock_db(&db), &connection_id).map_err(|e| e.to_string())
}

/// 校验分组名：非空且不超过 50 字符
fn validate_group_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("group name is required".into());
    }
    if name.chars().count() > 50 {
        return Err("group name is too long (max 50 characters)".into());
    }
    Ok(name.to_string())
}

#[tauri::command]
pub fn publish_group_list(db: State<Db>, connection_id: String) -> Result<Vec<PublishGroup>, String> {
    db::list_publish_groups(&lock_db(&db), &connection_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn publish_group_create(db: State<Db>, connection_id: String, name: String) -> Result<PublishGroup, String> {
    if connection_id.trim().is_empty() {
        return Err("connection_id is required".into());
    }
    let name = validate_group_name(&name)?;
    db::create_publish_group(&lock_db(&db), &connection_id, &name).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn publish_group_rename(db: State<Db>, id: i64, name: String) -> Result<(), String> {
    let name = validate_group_name(&name)?;
    db::rename_publish_group(&lock_db(&db), id, &name).map_err(|e| e.to_string())
}

/// 删除分组：组内记录回到未分组收藏（pinned 保留）
#[tauri::command]
pub fn publish_group_delete(db: State<Db>, id: i64) -> Result<(), String> {
    db::delete_publish_group(&lock_db(&db), id).map_err(|e| e.to_string())
}

/// 整组复制：以新名新建分组，源组内所有收藏各复制一份挂到新组
#[tauri::command]
pub fn publish_group_copy(db: State<Db>, id: i64, name: String) -> Result<PublishGroup, String> {
    let name = validate_group_name(&name)?;
    let conn = lock_db(&db);
    let connection_id: String = conn
        .query_row("SELECT connection_id FROM publish_groups WHERE id = ?1", [id], |r| r.get(0))
        .map_err(|_| "publish group not found".to_string())?;
    db::copy_publish_group(&conn, id, &connection_id, &name).map_err(|e| e.to_string())
}

/// 拖拽归组：拖入分组 = 收藏 + 归组；拖回「收藏」= 仅收藏（groupId 传 null）
#[tauri::command]
pub fn publish_history_move_to_group(db: State<Db>, id: i64, group_id: Option<i64>) -> Result<(), String> {
    let conn = lock_db(&db);
    if let Some(gid) = group_id {
        let found: Option<i64> = conn
            .query_row("SELECT 1 FROM publish_groups WHERE id = ?1", [gid], |r| r.get(0))
            .ok();
        if found.is_none() {
            return Err("publish group not found".into());
        }
    }
    db::set_publish_history_group(&conn, id, group_id).map_err(|e| e.to_string())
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

// ---------------------------------------------------------------- env vars

/// 环境变量 key 校验：非空、≤64 字符、仅 [A-Za-z0-9_.-]（key 会出现在 ${env.key} 占位符里）
fn validate_env_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("environment variable key is required".into());
    }
    if key.chars().count() > 64 {
        return Err("environment variable key is too long (max 64 characters)".into());
    }
    if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-') {
        return Err("environment variable key may only contain letters, digits, '_', '.' or '-'".into());
    }
    Ok(())
}

/// 把 UNIQUE 约束错误转为可读提示（重复 key）
fn env_db_err(key: &str, e: rusqlite::Error) -> String {
    if e.to_string().contains("UNIQUE") {
        format!("environment variable '{key}' already exists")
    } else {
        e.to_string()
    }
}

#[tauri::command]
pub fn env_var_list(db: State<Db>) -> Result<Vec<EnvVar>, String> {
    db::list_env_vars(&lock_db(&db)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn env_var_add(db: State<Db>, key: String, value: String) -> Result<EnvVar, String> {
    let key = key.trim();
    validate_env_key(key)?;
    db::insert_env_var(&lock_db(&db), key, &value).map_err(|e| env_db_err(key, e))
}

#[tauri::command]
pub fn env_var_update(db: State<Db>, id: i64, key: String, value: String) -> Result<(), String> {
    let key = key.trim();
    validate_env_key(key)?;
    db::update_env_var(&lock_db(&db), id, key, &value).map_err(|e| env_db_err(key, e))
}

#[tauri::command]
pub fn env_var_delete(db: State<Db>, id: i64) -> Result<(), String> {
    db::delete_env_var(&lock_db(&db), id).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- rules（定时发送）

/// 调度参数合法性：能算出 next_fire 才放行（单次过期 / cron 非法 / 间隔非法都在此拦下）
fn validate_rule_input(input: &RuleInput) -> Result<(), String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err("rule name is required".into());
    }
    if name.chars().count() > 50 {
        return Err("rule name is too long (max 50 characters)".into());
    }
    let topic = input.topic.trim();
    if topic.is_empty() {
        return Err("topic is required".into());
    }
    // MQTT 规范禁止 PUBLISH 携带通配符（MQTT-3.3.2-2），到点发送同样会被 broker 断连
    if topic.contains('+') || topic.contains('#') {
        return Err("publish topic must not contain wildcard characters ('+' or '#')".into());
    }
    let now = db::now_ms();
    match input.sched_kind.as_str() {
        schedule::KIND_INTERVAL => {
            let v: serde_json::Value = serde_json::from_str(&input.sched_cfg)
                .map_err(|_| "invalid schedule config".to_string())?;
            let every = v.get("every").and_then(|x| x.as_i64()).unwrap_or(0);
            if !(1..=86_400).contains(&every) {
                return Err("interval must be between 1 and 86400".into());
            }
            if !matches!(v.get("unit").and_then(|x| x.as_str()), Some("s") | Some("m") | Some("h")) {
                return Err("interval unit must be s / m / h".into());
            }
            if let Some(max) = v.get("maxRuns") {
                if !max.is_null() && max.as_i64().map(|n| n < 1).unwrap_or(true) {
                    return Err("maxRuns must be a positive integer".into());
                }
            }
        }
        schedule::KIND_DAILY => {
            let v: serde_json::Value = serde_json::from_str(&input.sched_cfg)
                .map_err(|_| "invalid schedule config".to_string())?;
            let times = v
                .get("times")
                .and_then(|x| x.as_array())
                .ok_or("daily times required")?;
            if times.is_empty() || times.len() > 24 {
                return Err("daily times must contain 1-24 entries".into());
            }
            // 时间合法性交给 next_fire 试算（任一时刻格式非法 → None）
            if schedule::next_fire_ts(schedule::KIND_DAILY, &input.sched_cfg, now).is_none() {
                return Err("invalid daily time format (HH:mm[:ss])".into());
            }
        }
        schedule::KIND_ONCE => {
            let at = schedule::next_fire_ts(schedule::KIND_ONCE, &input.sched_cfg, 0)
                .ok_or("invalid once time")?;
            if at <= now {
                return Err("once time must be in the future".into());
            }
        }
        schedule::KIND_CRON => {
            if schedule::next_fire_ts(schedule::KIND_CRON, &input.sched_cfg, now).is_none() {
                return Err("invalid cron expression (sec min hour dom mon dow)".into());
            }
        }
        _ => return Err("unknown schedule kind".into()),
    }
    Ok(())
}

#[tauri::command]
pub fn rule_list(db: State<Db>, connection_id: String) -> Result<Vec<RuleInfo>, String> {
    db::list_rule_infos(&lock_db(&db), &connection_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rule_save(
    db: State<'_, Db>,
    mgr: State<'_, MqttManager>,
    input: RuleInput,
) -> Result<RuleInfo, String> {
    validate_rule_input(&input)?;
    let now = db::now_ms();
    let next_fire = if input.enabled {
        schedule::next_fire_ts(&input.sched_kind, &input.sched_cfg, now)
    } else {
        None
    };
    let connection_id = input.connection_id.clone();
    let info = {
        let conn = lock_db(&db);
        match input.id {
            Some(id) => {
                db::update_rule(&conn, id, &input, next_fire).map_err(|e| e.to_string())?;
                db::list_rule_infos(&conn, &connection_id)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|r| r.rule.id == id)
                    .ok_or_else(|| "rule not found".to_string())?
            }
            None => {
                let rule = db::insert_rule(&conn, &input, next_fire).map_err(|e| e.to_string())?;
                RuleInfo { rule, last_run_ts: None, last_status: None, last_detail: None }
            }
        }
    };
    if mgr.is_running(&connection_id) {
        let _ = mgr.send(&connection_id, ConnCmd::ReloadRules).await;
    }
    Ok(info)
}

#[tauri::command]
pub async fn rule_delete(db: State<'_, Db>, mgr: State<'_, MqttManager>, id: i64) -> Result<(), String> {
    let connection_id = {
        let conn = lock_db(&db);
        let rule = db::get_rule(&conn, id).map_err(|e| e.to_string())?;
        db::delete_rule(&conn, id).map_err(|e| e.to_string())?;
        rule.map(|r| r.connection_id)
    };
    if let Some(cid) = connection_id {
        if mgr.is_running(&cid) {
            let _ = mgr.send(&cid, ConnCmd::ReloadRules).await;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn rule_set_enabled(
    db: State<'_, Db>,
    mgr: State<'_, MqttManager>,
    id: i64,
    enabled: bool,
) -> Result<RuleInfo, String> {
    let now = db::now_ms();
    let info = {
        let conn = lock_db(&db);
        let rule = db::get_rule(&conn, id).map_err(|e| e.to_string())?.ok_or("rule not found")?;
        let next_fire = if enabled {
            schedule::next_fire_ts(&rule.sched_kind, &rule.sched_cfg, now)
        } else {
            None
        };
        db::set_rule_enabled(&conn, id, enabled, next_fire).map_err(|e| e.to_string())?;
        db::list_rule_infos(&conn, &rule.connection_id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.rule.id == id)
            .ok_or_else(|| "rule not found".to_string())?
    };
    let cid = info.rule.connection_id.clone();
    if mgr.is_running(&cid) {
        let _ = mgr.send(&cid, ConnCmd::ReloadRules).await;
    }
    Ok(info)
}
