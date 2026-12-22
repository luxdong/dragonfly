//! MQTT 连接管理器
//!
//! 每条连接由两个 tokio 任务承载：
//! - **网络任务**专职 poll rumqttc EventLoop，只与停止信号竞争。绝不与其它分支 select：
//!   rumqttc 的一次重连是 DNS+TCP+CONNACK 的完整链路，被中途取消就会永远卡在重连；
//!   poll 失败后稍候 RETRY_DELAY 再试
//! - **连接任务**处理命令（mpsc 下发、publish/subscribe/unsubscribe 以 oneshot 回传真实
//!   发送结果，失败原样返回调用方、不污染连接状态；disconnect 即发即忘）、连接状态事件、
//!   消息缓冲（>=FLUSH_AT 条或 150ms 事务写入 SQLite）并向前端推送事件
//! - 连接状态变化以 `conn-status` 事件广播给前端
//! - 网络错误时 rumqttc 自带重连，这里限制"从未连上过"的失败次数避免无限重试
//!
//! 传输协议对齐 MQTTX：mqtt / mqtts / ws / wss
//! - mqtts/wss：rustls，支持 CA + 双向认证（客户端证书/私钥）、跳过校验、系统根证书兜底
//! - ws/wss：rumqttc 要求 broker_addr 传完整 ws:// 或 wss:// URL（含路径）

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chrono::Local;
use rumqttc::{
    AsyncClient, Event, EventLoop, Incoming, LastWill, MqttOptions, QoS, TlsConfiguration, Transport,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, oneshot};

use crate::db::{self, ConnectionProfile, Db, MessageRecord, Rule, Subscription};
use crate::schedule;

const EVENT_STATUS: &str = "conn-status";
const EVENT_MESSAGES: &str = "messages";
/// 单批消息达到该条数立即落库/推送
const FLUSH_AT: usize = 100;
/// poll 失败后重试前的间隔：快速重试尽快恢复，同时避免密集失败打满 DNS/连接栈
const RETRY_DELAY: Duration = Duration::from_millis(200);
const MAX_PACKET_SIZE: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnStatusEvent {
    pub id: String,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageBatchEvent {
    pub connection_id: String,
    pub items: Vec<MessageRecord>,
}

/// 需要真实发送结果的请求（结果经 oneshot 回传调用方，失败不污染连接状态）
pub enum ConnRequest {
    Publish {
        topic: String,
        qos: u8,
        retain: bool,
        payload: Vec<u8>,
    },
    Subscribe {
        topic: String,
        qos: u8,
    },
    Unsubscribe {
        topic: String,
    },
}

pub enum ConnCmd {
    Publish {
        topic: String,
        qos: u8,
        retain: bool,
        payload: Vec<u8>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Subscribe {
        topic: String,
        qos: u8,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Unsubscribe {
        topic: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Disconnect,
    /// 规则增删改/启停后重载本连接的定时规则（引擎按最新表继续调度）
    ReloadRules,
}

pub struct MqttManager {
    app: AppHandle,
    conns: Mutex<HashMap<String, Arc<mpsc::Sender<ConnCmd>>>>,
    /// 串行化 connect：并发 connect 会双双通过重入检查、后者覆盖前者句柄，
    /// 旧任务清理 remove_handle 时会误删新任务句柄，产生收不到 Disconnect 的孤儿任务
    connect_gate: tokio::sync::Mutex<()>,
}

impl MqttManager {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            conns: Mutex::new(HashMap::new()),
            connect_gate: tokio::sync::Mutex::new(()),
        }
    }

    pub async fn connect(&self, profile: ConnectionProfile, subs: Vec<Subscription>) -> Result<(), String> {
        let _gate = self.connect_gate.lock().await;
        // 连接重入：先优雅断开旧连接并等待其退出（对齐 MQTTX 重新连接语义）
        let existing = self.conns.lock().unwrap().get(&profile.id).cloned();
        if let Some(tx) = existing {
            let _ = tx.send(ConnCmd::Disconnect).await;
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while self.is_running(&profile.id) {
                if std::time::Instant::now() > deadline {
                    return Err("previous connection is still shutting down".into());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        self.emit_status(&profile.id, "connecting", None);
        let (client, el) = match build_client(&profile) {
            Ok(p) => p,
            Err(e) => {
                self.emit_status(&profile.id, "error", Some(e.clone()));
                return Err(e);
            }
        };
        let (tx, rx) = mpsc::channel::<ConnCmd>(256);
        let tx = Arc::new(tx);
        self.conns.lock().unwrap().insert(profile.id.clone(), tx.clone());
        let app = self.app.clone();
        let id = profile.id.clone();
        tokio::spawn(async move {
            run_connection(app, id, profile, subs, client, el, rx, tx).await;
        });
        Ok(())
    }

    async fn get_tx(&self, id: &str) -> Result<Arc<mpsc::Sender<ConnCmd>>, String> {
        let conns = self.conns.lock().unwrap();
        conns
            .get(id)
            .cloned()
            .ok_or_else(|| "connection is not running".to_string())
    }

    /// 即发即忘的控制命令（Disconnect）
    pub async fn send(&self, id: &str, cmd: ConnCmd) -> Result<(), String> {
        let tx = self.get_tx(id).await?;
        tx.send(cmd).await.map_err(|_| "connection has stopped".to_string())
    }

    /// 需要真实发送结果的请求：等待连接任务回传，失败原样返回（不污染连接状态）
    pub async fn request(&self, id: &str, req: ConnRequest) -> Result<(), String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = match req {
            ConnRequest::Publish { topic, qos, retain, payload } => {
                ConnCmd::Publish { topic, qos, retain, payload, reply: reply_tx }
            }
            ConnRequest::Subscribe { topic, qos } => ConnCmd::Subscribe { topic, qos, reply: reply_tx },
            ConnRequest::Unsubscribe { topic } => ConnCmd::Unsubscribe { topic, reply: reply_tx },
        };
        let tx = self.get_tx(id).await?;
        tx.send(cmd).await.map_err(|_| "connection has stopped".to_string())?;
        // 10s 兜底：连接任务卡死时不让命令层永久挂起
        match tokio::time::timeout(Duration::from_secs(10), reply_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("connection has stopped".to_string()),
            Err(_) => Err("connection is busy; request timed out".into()),
        }
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.conns.lock().unwrap().contains_key(id)
    }

    /// 仅当 map 中仍是自己的句柄时才移除：旧任务清理不得误删新连接的句柄，
    /// 否则新任务永远收不到 Disconnect（"断开了消息还在刷"的孤儿根源）
    fn remove_handle(&self, id: &str, tx: &Arc<mpsc::Sender<ConnCmd>>) {
        let mut conns = self.conns.lock().unwrap();
        if let Some(cur) = conns.get(id) {
            if Arc::ptr_eq(cur, tx) {
                conns.remove(id);
            }
        }
    }

    fn emit_status(&self, id: &str, status: &str, error: Option<String>) {
        let _ = self.app.emit(
            EVENT_STATUS,
            ConnStatusEvent {
                id: id.into(),
                status: status.into(),
                error,
            },
        );
    }
}

// ---------------------------------------------------------------- tls

/// 构建 rustls 客户端配置（供管理器与集成测试共用）：
/// - `ca_pem` 非空：用它做服务端校验；为空：回退系统根证书
/// - `cert_pem`/`key_pem` 非空：启用双向认证（对齐阿里云等需要三证书的场景）
/// - `insecure`：跳过服务端证书校验（自签名场景）
pub fn build_tls_config(
    ca_pem: &str,
    cert_pem: &str,
    key_pem: &str,
    insecure: bool,
) -> Result<rustls::ClientConfig, String> {
    let mut roots = rustls::RootCertStore::empty();
    if !ca_pem.trim().is_empty() {
        let mut reader = std::io::BufReader::new(ca_pem.as_bytes());
        for cert in rustls_pemfile::certs(&mut reader) {
            let cert = cert.map_err(|e| format!("parse CA certificate: {e}"))?;
            roots
                .add(cert)
                .map_err(|e| format!("add CA certificate: {e}"))?;
        }
        if roots.is_empty() {
            return Err("CA certificate file contains no certificate".into());
        }
    } else {
        // 未提供 CA：使用操作系统根证书
        let native = rustls_native_certs::load_native_certs()
            .map_err(|e| format!("load system certificates: {e}"))?;
        for cert in native {
            let _ = roots.add(cert);
        }
        if roots.is_empty() {
            return Err("no system certificates available; provide a CA certificate".into());
        }
    }

    if cert_pem.trim().is_empty() != key_pem.trim().is_empty() {
        return Err("client certificate and private key must be provided together".into());
    }

    let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
    let mut config = if !cert_pem.trim().is_empty() && !key_pem.trim().is_empty() {
        let mut cert_reader = std::io::BufReader::new(cert_pem.as_bytes());
        let certs: Vec<_> = rustls_pemfile::certs(&mut cert_reader)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("parse client certificate: {e}"))?;
        if certs.is_empty() {
            return Err("client certificate file contains no certificate".into());
        }
        let mut key_reader = std::io::BufReader::new(key_pem.as_bytes());
        let key = rustls_pemfile::private_key(&mut key_reader)
            .map_err(|e| format!("parse client private key: {e}"))?
            .ok_or_else(|| "client key file contains no private key".to_string())?;
        builder
            .with_client_auth_cert(certs, key)
            .map_err(|e| format!("invalid client certificate/key pair: {e}"))?
    } else {
        builder.with_no_client_auth()
    };

    if insecure {
        config
            .dangerous()
            .set_certificate_verifier(Arc::new(NoVerify));
    }
    Ok(config)
}

// ---------------------------------------------------------------- client

/// client 侧句柄（publish/subscribe/disconnect 的入口），归连接任务所有
enum ClientHandle {
    V4(AsyncClient),
    V5(rumqttc::v5::AsyncClient),
}

/// 事件循环，归网络任务所有（专职 poll，见模块注释）
enum LoopPair {
    V4(EventLoop),
    V5(rumqttc::v5::EventLoop),
}

fn qos4(q: u8) -> QoS {
    match q {
        1 => QoS::AtLeastOnce,
        2 => QoS::ExactlyOnce,
        _ => QoS::AtMostOnce,
    }
}

fn qos5(q: u8) -> rumqttc::v5::mqttbytes::QoS {
    match q {
        1 => rumqttc::v5::mqttbytes::QoS::AtLeastOnce,
        2 => rumqttc::v5::mqttbytes::QoS::ExactlyOnce,
        _ => rumqttc::v5::mqttbytes::QoS::AtMostOnce,
    }
}

fn qos_u8(q: rumqttc::v5::mqttbytes::QoS) -> u8 {
    match q {
        rumqttc::v5::mqttbytes::QoS::AtLeastOnce => 1,
        rumqttc::v5::mqttbytes::QoS::ExactlyOnce => 2,
        _ => 0,
    }
}

fn tls_configuration(profile: &ConnectionProfile) -> Result<TlsConfiguration, String> {
    let config = build_tls_config(
        &profile.ca,
        &profile.client_cert,
        &profile.client_key,
        profile.ssl_insecure,
    )?;
    Ok(TlsConfiguration::Rustls(Arc::new(config)))
}

fn ws_broker_addr(profile: &ConnectionProfile) -> String {
    let scheme = if profile.protocol == "wss" { "wss" } else { "ws" };
    let mut path = profile.ws_path.trim().to_string();
    if path.is_empty() {
        path = "/mqtt".into();
    }
    if !path.starts_with('/') {
        path = format!("/{path}");
    }
    format!("{}://{}:{}{}", scheme, profile.host, profile.port, path)
}

fn build_client(profile: &ConnectionProfile) -> Result<(ClientHandle, LoopPair), String> {
    let transport = match profile.protocol.as_str() {
        "mqtts" => Some(Transport::tls_with_config(tls_configuration(profile)?)),
        "wss" => Some(Transport::wss_with_config(tls_configuration(profile)?)),
        "ws" => Some(Transport::ws()),
        _ => None, // mqtt: tcp
    };

    let creds = profile
        .username
        .clone()
        .map(|u| (u, profile.password.clone().unwrap_or_default()));

    // ws/wss 时 rumqttc 要求 broker_addr 为完整 URL（域名与端口从 URL 解析）
    let is_ws = matches!(profile.protocol.as_str(), "ws" | "wss");
    let addr = if is_ws {
        ws_broker_addr(profile)
    } else {
        profile.host.clone()
    };

    let will = (!profile.will_topic.trim().is_empty()).then(|| {
        (
            profile.will_topic.trim().to_string(),
            profile.will_payload.as_bytes().to_vec(),
            profile.will_qos,
            profile.will_retain,
        )
    });

    if profile.protocol_version == 5 {
        let mut opts = rumqttc::v5::MqttOptions::new(&profile.client_id, addr, profile.port);
        opts.set_keep_alive(Duration::from_secs(profile.keepalive as u64));
        opts.set_clean_start(profile.clean_session);
        opts.set_connection_timeout(profile.connect_timeout);
        opts.set_max_packet_size(Some(MAX_PACKET_SIZE as u32));
        if let Some((u, p)) = creds {
            opts.set_credentials(u, p);
        }
        if let Some((topic, message, qos, retain)) = will {
            opts.set_last_will(rumqttc::v5::mqttbytes::v5::LastWill {
                topic: topic.into_bytes().into(),
                message: message.into(),
                qos: qos5(qos),
                retain,
                properties: None,
            });
        }
        if let Some(t) = transport {
            opts.set_transport(t);
        }
        let (client, eventloop) = rumqttc::v5::AsyncClient::new(opts, 256);
        Ok((ClientHandle::V5(client), LoopPair::V5(eventloop)))
    } else {
        let mut opts = MqttOptions::new(&profile.client_id, addr, profile.port);
        opts.set_keep_alive(Duration::from_secs(profile.keepalive as u64));
        opts.set_clean_session(profile.clean_session);
        opts.set_max_packet_size(MAX_PACKET_SIZE, MAX_PACKET_SIZE);
        if let Some((u, p)) = creds {
            opts.set_credentials(u, p);
        }
        if let Some((topic, message, qos, retain)) = will {
            opts.set_last_will(LastWill {
                topic,
                message: message.into(),
                qos: qos4(qos),
                retain,
            });
        }
        if let Some(t) = transport {
            opts.set_transport(t);
        }
        let (client, mut eventloop) = AsyncClient::new(opts, 256);
        // v4 的连接超时位于 EventLoop 的 NetworkOptions
        let mut network = rumqttc::NetworkOptions::new();
        network.set_connection_timeout(profile.connect_timeout);
        eventloop.set_network_options(network);
        Ok((ClientHandle::V4(client), LoopPair::V4(eventloop)))
    }
}

// ---------------------------------------------------------------- event loop

/// 网络任务上报给连接任务的事件（Error 由 poll 失败映射而来）
enum LoopEvent {
    Connected,
    Publish {
        topic: String,
        qos: u8,
        retain: bool,
        payload: Vec<u8>,
    },
    BrokerDisconnect,
    Error(String),
}

async fn poll_pair(pair: &mut LoopPair) -> Result<Option<LoopEvent>, String> {
    match pair {
        LoopPair::V4(el) => match el.poll().await {
            Ok(Event::Incoming(incoming)) => Ok(v4_incoming(incoming)),
            Ok(_) => Ok(None),
            Err(e) => Err(e.to_string()),
        },
        LoopPair::V5(el) => match el.poll().await {
            Ok(rumqttc::v5::Event::Incoming(incoming)) => Ok(v5_incoming(incoming)),
            Ok(_) => Ok(None),
            Err(e) => Err(e.to_string()),
        },
    }
}

fn v4_incoming(incoming: Incoming) -> Option<LoopEvent> {
    match incoming {
        Incoming::ConnAck(_) => Some(LoopEvent::Connected),
        Incoming::Publish(p) => Some(LoopEvent::Publish {
            topic: p.topic,
            qos: match p.qos {
                QoS::AtLeastOnce => 1,
                QoS::ExactlyOnce => 2,
                _ => 0,
            },
            retain: p.retain,
            payload: p.payload.to_vec(),
        }),
        Incoming::Disconnect => Some(LoopEvent::BrokerDisconnect),
        _ => None,
    }
}

fn v5_incoming(incoming: rumqttc::v5::Incoming) -> Option<LoopEvent> {
    match incoming {
        rumqttc::v5::Incoming::ConnAck(_) => Some(LoopEvent::Connected),
        rumqttc::v5::Incoming::Publish(p) => Some(LoopEvent::Publish {
            topic: String::from_utf8_lossy(&p.topic).to_string(),
            qos: qos_u8(p.qos),
            retain: p.retain,
            payload: p.payload.to_vec(),
        }),
        rumqttc::v5::Incoming::Disconnect(_) => Some(LoopEvent::BrokerDisconnect),
        _ => None,
    }
}

/// 网络任务：专职 poll 事件循环并上报事件。
///
/// 之所以独立成任务：此前与 flush tick / 命令分支同处一个 select!，其它分支每轮就绪
/// 都会取消进行中的 poll，重连尝试（DNS+TCP+CONNACK 完整链路）只要超过 150ms 就被
/// 掐断重来，网络恢复中会永远卡在"重连中"。本任务只与停止信号竞争，poll 一旦发起
/// 必然跑完或失败。
async fn run_network_task(
    mut el: LoopPair,
    mut stop_rx: oneshot::Receiver<()>,
    ev_tx: mpsc::Sender<LoopEvent>,
) {
    loop {
        let ev = tokio::select! {
            ev = poll_pair(&mut el) => match ev {
                Ok(Some(ev)) => Some(ev),
                Ok(None) => None,
                Err(e) => Some(LoopEvent::Error(e)),
            },
            _ = &mut stop_rx => break,
        };
        if let Some(ev) = ev {
            let is_err = matches!(ev, LoopEvent::Error(_));
            if ev_tx.send(ev).await.is_err() {
                break; // 连接任务已退出
            }
            if is_err {
                // 失败后稍候再试；停止信号优先，收尾不拖沓
                tokio::select! {
                    _ = tokio::time::sleep(RETRY_DELAY) => {}
                    _ = &mut stop_rx => break,
                }
            }
        }
    }
}

async fn send_publish(
    client: &ClientHandle,
    topic: String,
    qos: u8,
    retain: bool,
    payload: Vec<u8>,
) -> Result<(), String> {
    match client {
        ClientHandle::V4(c) => {
            c.publish(topic, qos4(qos), retain, payload)
                .await
                .map_err(|e| e.to_string())
        }
        ClientHandle::V5(c) => {
            c.publish(topic, qos5(qos), retain, payload)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

async fn send_subscribe(client: &ClientHandle, topic: &str, qos: u8) -> Result<(), String> {
    match client {
        ClientHandle::V4(c) => c.subscribe(topic, qos4(qos)).await.map_err(|e| e.to_string()),
        ClientHandle::V5(c) => c.subscribe(topic, qos5(qos)).await.map_err(|e| e.to_string()),
    }
}

async fn send_unsubscribe(client: &ClientHandle, topic: &str) -> Result<(), String> {
    match client {
        ClientHandle::V4(c) => c.unsubscribe(topic).await.map_err(|e| e.to_string()),
        ClientHandle::V5(c) => c.unsubscribe(topic).await.map_err(|e| e.to_string()),
    }
}

/// 入站消息是否属于任一在线订阅（MQTT 通配符语义，复用 db::topic_match）。
/// 退订后 broker 竞态回投的消息在此被过滤（UNSUBACK 先于路由表生效）。
fn message_wanted(live_subs: &[(String, u8)], topic: &str) -> bool {
    live_subs.iter().any(|(filter, _)| db::topic_match(filter, topic))
}

#[cfg(test)]
mod tests {
    use super::message_wanted;

    fn subs(topics: &[&str]) -> Vec<(String, u8)> {
        topics.iter().map(|t| (t.to_string(), 0)).collect()
    }

    #[test]
    fn message_wanted_matches_live_filters() {
        let live = subs(&["sensor/#", "a/+/c"]);
        assert!(message_wanted(&live, "sensor/temp/1"));
        assert!(message_wanted(&live, "a/b/c"));
        assert!(!message_wanted(&live, "a/b/d"));
    }

    #[test]
    fn message_wanted_after_unsubscribe_drops_topic() {
        // 退订 sensor/# 后（含竞态回投窗口），其下消息一律不再入列
        let live = subs(&["other/topic"]);
        assert!(!message_wanted(&live, "sensor/temp"));
    }

    #[test]
    fn message_wanted_overlapping_filters_kept_while_one_remains() {
        // 同时订阅 a/# 与 a/b：退订 a/# 后 a/b 仍应保留
        let live = subs(&["a/b"]);
        assert!(message_wanted(&live, "a/b"));
        assert!(!message_wanted(&live, "a/c"));
    }
}

async fn send_disconnect(client: &ClientHandle) -> Result<(), String> {
    match client {
        ClientHandle::V4(c) => c.disconnect().await.map_err(|e| e.to_string()),
        ClientHandle::V5(c) => c.disconnect().await.map_err(|e| e.to_string()),
    }
}

fn decode_payload(bytes: &[u8]) -> (String, bool) {
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), false),
        Err(_) => (BASE64.encode(bytes), true),
    }
}

fn flush_buffer(app: &AppHandle, id: &str, buffer: &mut Vec<MessageRecord>) {
    if buffer.is_empty() {
        return;
    }
    let state = app.state::<Db>();
    let conn = state.0.lock().unwrap();
    let result = db::insert_messages(&conn, buffer);
    drop(conn);
    match result {
        Ok(()) => {
            let batch = MessageBatchEvent {
                connection_id: id.to_string(),
                items: std::mem::take(buffer),
            };
            let _ = app.emit(EVENT_MESSAGES, batch);
        }
        Err(e) => {
            eprintln!("[mqtt:{id}] failed to persist messages: {e}");
            buffer.clear();
        }
    }
}

// ---------------------------------------------------------------- 定时发送引擎

/// `${seq}` 自增序号：全局内存计数，从 1 起，应用重启归零（与前端说明一致）
static ENGINE_SEQ: AtomicU64 = AtomicU64::new(0);
/// xorshift64 状态（随机数生成用，避免引入 rand 依赖）
static RNG_STATE: AtomicU64 = AtomicU64::new(0);

/// 每连接引擎的常驻状态：规则表 + 环境变量缓存（规则/环境变量变更后经 ReloadRules 重载）
struct EngineState {
    rules: Vec<Rule>,
    env: HashMap<String, String>,
}

fn load_engine_state(app: &AppHandle, id: &str) -> EngineState {
    let state = app.state::<Db>();
    let conn = state.0.lock().unwrap();
    let rules = db::list_rules(&conn, id).unwrap_or_default();
    let env = db::list_env_vars(&conn)
        .unwrap_or_default()
        .into_iter()
        .map(|v| (v.key, v.value))
        .collect();
    EngineState { rules, env }
}

/// 引擎秒级 tick：到点的启用规则逐条处理。
/// - 未连接：记 skipped 并推进 next_fire（断线不排队、不投递）
/// - payload/topic 含未定义的环境变量：记 error 并推进（不发送）
/// - 已连接：真实发送，成功写 run(ok)+累计次数+进消息列表(origin=1，不进发布历史)；
///   失败写 run(error) 并推进 next_fire 防紧循环
/// - interval 参数带 maxRuns 且达到上限：发送成功后自动停用
async fn engine_tick(
    app: &AppHandle,
    id: &str,
    client: &ClientHandle,
    eng: &mut EngineState,
    connected: bool,
    buffer: &mut Vec<MessageRecord>,
) {
    if eng.rules.is_empty() {
        return;
    }
    let now = db::now_ms();
    let due: Vec<Rule> = eng
        .rules
        .iter()
        .filter(|r| r.enabled && r.next_fire_ts.map_or(false, |t| t <= now))
        .cloned()
        .collect();
    for rule in due {
        let next = schedule::next_fire_ts(&rule.sched_kind, &rule.sched_cfg, now);
        let state = app.state::<Db>();

        if !connected {
            let conn = state.0.lock().unwrap();
            let _ = db::insert_rule_run(&conn, rule.id, now, "skipped", "connection offline");
            let _ = db::touch_rule_next_fire(&conn, rule.id, next);
            drop(conn);
            sync_rule_local(eng, &rule, false, next);
            continue;
        }

        let (topic, miss_t) = resolve_dyn(&rule.topic, &eng.env);
        let (payload, miss_p) = resolve_dyn(&rule.payload, &eng.env);
        let mut missing = miss_t;
        for m in miss_p {
            if !missing.contains(&m) {
                missing.push(m);
            }
        }
        if !missing.is_empty() {
            let detail = format!("undefined env: {}", missing.join(", "));
            let conn = state.0.lock().unwrap();
            let _ = db::insert_rule_run(&conn, rule.id, now, "error", &detail);
            let _ = db::touch_rule_next_fire(&conn, rule.id, next);
            drop(conn);
            eprintln!("[mqtt:{id}] rule '{}' skipped: {detail}", rule.name);
            sync_rule_local(eng, &rule, false, next);
            continue;
        }

        let res = send_publish(client, topic.clone(), rule.qos, rule.retain, payload.clone().into_bytes()).await;
        let now2 = db::now_ms();
        let next2 = schedule::next_fire_ts(&rule.sched_kind, &rule.sched_cfg, now2);
        let max_runs = serde_json::from_str::<serde_json::Value>(&rule.sched_cfg)
            .ok()
            .and_then(|v| v.get("maxRuns").and_then(|x| x.as_i64()));
        let will_pause = res.is_ok() && max_runs.map_or(false, |m| rule.run_count + 1 >= m);
        {
            let conn = state.0.lock().unwrap();
            match &res {
                Ok(()) => {
                    let detail = if will_pause { "max runs reached, auto paused" } else { "" };
                    let _ = db::insert_rule_run(&conn, rule.id, now2, "ok", detail);
                    if will_pause {
                        let _ = db::set_rule_enabled(&conn, rule.id, false, None);
                    } else {
                        let _ = db::touch_rule_fired(&conn, rule.id, next2);
                    }
                }
                Err(e) => {
                    let _ = db::insert_rule_run(&conn, rule.id, now2, "error", &e.to_string());
                    let _ = db::touch_rule_next_fire(&conn, rule.id, next2);
                }
            }
        }
        match &res {
            Ok(()) => {
                buffer.push(MessageRecord {
                    id: 0,
                    connection_id: id.to_string(),
                    direction: 1,
                    topic,
                    qos: rule.qos,
                    retain: rule.retain,
                    payload,
                    payload_binary: false,
                    ts: now2,
                    origin: 1,
                });
                if buffer.len() >= FLUSH_AT {
                    flush_buffer(app, id, buffer);
                }
            }
            Err(e) => {
                eprintln!("[mqtt:{id}] rule '{}' publish failed: {e}", rule.name);
            }
        }
        sync_rule_local(eng, &rule, res.is_ok(), next2);
    }
}

/// 同步本地规则副本（DB 已写回，本地不再用旧 next_fire/enabled 触发）
fn sync_rule_local(eng: &mut EngineState, fired: &Rule, success: bool, next_fire_ts: Option<i64>) {
    if let Some(lr) = eng.rules.iter_mut().find(|x| x.id == fired.id) {
        if success {
            lr.run_count += 1;
        }
        lr.next_fire_ts = next_fire_ts;
        let max_runs = serde_json::from_str::<serde_json::Value>(&lr.sched_cfg)
            .ok()
            .and_then(|v| v.get("maxRuns").and_then(|x| x.as_i64()));
        if success && max_runs.map_or(false, |m| lr.run_count >= m) {
            lr.enabled = false;
        }
    }
}

fn rand_below(n: u64) -> u64 {
    if n <= 1 {
        return 0;
    }
    let mut s = RNG_STATE.load(Ordering::Relaxed);
    if s == 0 {
        s = (db::now_ms() as u64) ^ 0x9E37_79B9_7F4A_7C15 | 1;
    }
    s ^= s << 13;
    s ^= s >> 7;
    s ^= s << 17;
    RNG_STATE.store(s, Ordering::Relaxed);
    s % n
}

const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// 引擎侧动态值解析：与前端 src/dynValues.ts 同文法（${name} / ${name:arg}）。
/// 未知生成器/非法参数原样保留；`${env.key}` 缺失时原样保留并把 key 收集进 missing。
fn resolve_dyn(text: &str, env: &HashMap<String, String>) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut missing: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut from = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$' && bytes[i + 1] == b'{' {
            if let Some(end) = text[i + 2..].find('}') {
                let content_end = i + 2 + end;
                out.push_str(&text[from..i]);
                let content = &text[i + 2..content_end];
                match resolve_one(content, env, &mut missing) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&text[i..=content_end]),
                }
                i = content_end + 1;
                from = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[from..]);
    (out, missing)
}

fn resolve_one(content: &str, env: &HashMap<String, String>, missing: &mut Vec<String>) -> Option<String> {
    let (name, arg) = match content.split_once(':') {
        Some((n, a)) => (n.trim(), a.trim()),
        None => (content.trim(), ""),
    };
    match name {
        "env" => {
            if arg.is_empty() {
                return None;
            }
            match env.get(arg) {
                Some(v) => Some(v.clone()),
                None => {
                    if !missing.iter().any(|m| m == arg) {
                        missing.push(arg.to_string());
                    }
                    None
                }
            }
        }
        "uuid" => Some(uuid::Uuid::new_v4().to_string()),
        "number" => {
            // rsplit_once 兼容负数下限（"-10-10" → min=-10, max=10）
            let (lo, hi) = if arg.is_empty() {
                (0, 100)
            } else {
                let (a, b) = arg.rsplit_once('-')?;
                let mut lo: i64 = a.trim().parse().ok()?;
                let mut hi: i64 = b.trim().parse().ok()?;
                if lo > hi {
                    std::mem::swap(&mut lo, &mut hi);
                }
                (lo, hi)
            };
            Some((lo + rand_below((hi - lo + 1) as u64) as i64).to_string())
        }
        "string" => {
            let len: usize = if arg.is_empty() { 8 } else { arg.parse().ok()? };
            let len = len.clamp(1, 1024);
            let mut s = String::with_capacity(len);
            for _ in 0..len {
                s.push(ALNUM[rand_below(ALNUM.len() as u64) as usize] as char);
            }
            Some(s)
        }
        "seq" => Some(ENGINE_SEQ.fetch_add(1, Ordering::Relaxed).to_string()),
        "date" => Some(Local::now().format("%Y-%m-%d").to_string()),
        "time" => Some(Local::now().format("%H:%M:%S").to_string()),
        "datetime" => Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
        "timestamp" => match arg {
            "s" => Some((db::now_ms() / 1000).to_string()),
            "" | "ms" => Some(db::now_ms().to_string()),
            _ => None,
        },
        _ => None,
    }
}

async fn run_connection(
    app: AppHandle,
    id: String,
    profile: ConnectionProfile,
    subs: Vec<Subscription>,
    client: ClientHandle,
    el: LoopPair,
    mut rx: mpsc::Receiver<ConnCmd>,
    tx: Arc<mpsc::Sender<ConnCmd>>,
) {
    let mgr = app.state::<MqttManager>();
    let (ev_tx, mut ev_rx) = mpsc::channel(1024);
    let (stop_tx, stop_rx) = oneshot::channel();
    let net_task = tokio::spawn(run_network_task(el, stop_rx, ev_tx));

    let mut buffer: Vec<MessageRecord> = Vec::new();
    let mut flush = tokio::time::interval(Duration::from_millis(150));
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // 在线订阅表：连接任务内的实时真值，随开关的在线订阅/退订同步增删。
    // 重连恢复订阅与入站消息过滤都以它为准——连接时的 DB 快照会因开关切换而过时，
    // 若照快照重订阅，已退订的 topic 会在断线重连后被静默复活（曾导致“退订后仍收消息”）。
    let mut live_subs: Vec<(String, u8)> = subs.iter().map(|s| (s.topic.clone(), s.qos)).collect();
    let mut err_streak = 0u32;
    let mut ever_connected = false;
    let mut terminal_status = "disconnected";

    // 定时引擎：上线先结算断线期间过期的启用规则（补 skipped + 推进 next_fire），再载入规则与环境变量
    {
        let state = app.state::<Db>();
        let conn = state.0.lock().unwrap();
        let _ = db::mark_stale_rules_skipped(&conn, &id, db::now_ms());
    }
    let mut engine = load_engine_state(&app, &id);
    // 已连接标志：网络层确认 CONNACK 后才投递定时消息；未连接时到点任务记 skipped
    let mut connected = false;
    let mut eng_tick = tokio::time::interval(Duration::from_millis(1000));
    eng_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            ev = ev_rx.recv() => match ev {
                Some(LoopEvent::Connected) => {
                    err_streak = 0;
                    connected = true;
                    mgr.emit_status(&id, "connected", None);
                    if profile.auto_resub {
                        for (topic, qos) in &live_subs {
                            if let Err(e) = send_subscribe(&client, topic, *qos).await {
                                eprintln!("[mqtt:{id}] resubscribe {topic} failed: {e}");
                            }
                        }
                    }
                    ever_connected = true;
                }
                Some(LoopEvent::Publish { topic, qos, retain, payload }) => {
                    // 退订后 broker 仍可能在极短窗口内回投（实测 broker.emqx.io 约 20%：
                    // UNSUBACK 已回、路由表尚未生效）。以 live_subs 为准，未订阅主题直接丢弃。
                    if !message_wanted(&live_subs, &topic) {
                        eprintln!("[mqtt:{id}] dropped message on unsubscribed topic {topic}");
                        continue;
                    }
                    let (text, binary) = decode_payload(&payload);
                    buffer.push(MessageRecord {
                        id: 0,
                        connection_id: id.clone(),
                        direction: 0,
                        topic,
                        qos,
                        retain,
                        payload: text,
                        payload_binary: binary,
                        ts: db::now_ms(),
                        origin: 0,
                    });
                    if buffer.len() >= FLUSH_AT {
                        flush_buffer(&app, &id, &mut buffer);
                    }
                }
                Some(LoopEvent::BrokerDisconnect) => {
                    connected = false;
                    mgr.emit_status(&id, "reconnecting", Some("broker disconnected".into()));
                }
                Some(LoopEvent::Error(e)) => {
                    err_streak += 1;
                    if err_streak == 1 || err_streak % 20 == 0 {
                        mgr.emit_status(&id, "reconnecting", Some(e.clone()));
                    }
                    if err_streak >= 30 && !ever_connected {
                        terminal_status = "error";
                        mgr.emit_status(&id, "error", Some(format!("connection failed: {e}")));
                        break;
                    }
                }
                None => break, // 网络任务已退出
            },
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    ConnCmd::Publish { topic, qos, retain, payload, reply } => {
                        let (text, binary) = decode_payload(&payload);
                        // 先真实发送：成功才计入消息列表；失败原样回传调用方（toast），不污染连接状态
                        let res = send_publish(&client, topic.clone(), qos, retain, payload).await;
                        if let Err(e) = &res {
                            eprintln!("[mqtt:{id}] publish {topic} failed: {e}");
                        } else {
                            buffer.push(MessageRecord {
                                id: 0,
                                connection_id: id.clone(),
                                direction: 1,
                                topic,
                                qos,
                                retain,
                                payload: text,
                                payload_binary: binary,
                                ts: db::now_ms(),
                                origin: 0,
                            });
                            if buffer.len() >= FLUSH_AT {
                                flush_buffer(&app, &id, &mut buffer);
                            }
                        }
                        let _ = reply.send(res);
                    }
                    ConnCmd::Subscribe { topic, qos, reply } => {
                        let res = send_subscribe(&client, &topic, qos).await;
                        if let Err(e) = &res {
                            eprintln!("[mqtt:{id}] subscribe {topic} failed: {e}");
                        } else if let Some(slot) = live_subs.iter_mut().find(|(t, _)| *t == topic) {
                            slot.1 = qos;
                        } else {
                            live_subs.push((topic, qos));
                        }
                        let _ = reply.send(res);
                    }
                    ConnCmd::Unsubscribe { topic, reply } => {
                        let res = send_unsubscribe(&client, &topic).await;
                        if let Err(e) = &res {
                            eprintln!("[mqtt:{id}] unsubscribe {topic} failed: {e}");
                        } else {
                            live_subs.retain(|(t, _)| *t != topic);
                        }
                        let _ = reply.send(res);
                    }
                    ConnCmd::Disconnect => {
                        let _ = send_disconnect(&client).await;
                        break;
                    }
                    ConnCmd::ReloadRules => {
                        engine = load_engine_state(&app, &id);
                    }
                }
            }
            _ = flush.tick() => {
                if !buffer.is_empty() {
                    flush_buffer(&app, &id, &mut buffer);
                }
            }
            _ = eng_tick.tick() => {
                engine_tick(&app, &id, &client, &mut engine, connected, &mut buffer).await;
            }
        }
    }

    // 收尾：先停网络任务再等其退出，最后才移除句柄（连接重入依赖 remove_handle 时机）。
    // drop(ev_rx) 让网络任务可能挂起的 send 立刻失败退出，避免与 net.await 互相等待。
    let _ = stop_tx.send(());
    drop(ev_rx);
    let _ = net_task.await;
    flush_buffer(&app, &id, &mut buffer);
    mgr.remove_handle(&id, &tx);
    mgr.emit_status(&id, terminal_status, None);
}

// ---------------------------------------------------------------- tls insecure verifier

#[derive(Debug)]
struct NoVerify;

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![
            rustls::SignatureScheme::ED25519,
            rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA512,
            rustls::SignatureScheme::RSA_PKCS1_SHA256,
            rustls::SignatureScheme::RSA_PKCS1_SHA384,
            rustls::SignatureScheme::RSA_PKCS1_SHA512,
        ]
    }
}
