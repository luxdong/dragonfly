/** 传输协议（对齐 MQTTX 协议下拉） */
export type Protocol = 'mqtt' | 'mqtts' | 'ws' | 'wss'

export interface ConnectionProfile {
  id: string
  name: string
  clientId: string
  host: string
  port: number
  username: string | null
  password: string | null
  protocol: Protocol
  wsPath: string
  /** 4 = MQTT 3.1.1, 5 = MQTT 5.0 */
  protocolVersion: number
  /** 派生：protocol 为 mqtts/wss */
  ssl: boolean
  sslInsecure: boolean
  ca: string
  /** CA 证书原始文件名（编辑回显用） */
  caName: string
  clientCert: string
  /** 客户端证书原始文件名（编辑回显用） */
  clientCertName: string
  clientKey: string
  /** 客户端私钥原始文件名（编辑回显用） */
  clientKeyName: string
  willTopic: string
  willPayload: string
  willQos: number
  willRetain: boolean
  keepalive: number
  cleanSession: boolean
  connectTimeout: number
  autoResub: boolean
  description: string
  createdAt: number
  updatedAt: number
}

export interface ConnectionInput {
  id?: string
  name: string
  clientId?: string
  host: string
  port: number
  username?: string | null
  password?: string | null
  protocol?: Protocol
  wsPath?: string
  protocolVersion?: number
  sslInsecure?: boolean
  ca?: string
  caName?: string
  clientCert?: string
  clientCertName?: string
  clientKey?: string
  clientKeyName?: string
  willTopic?: string
  willPayload?: string
  willQos?: number
  willRetain?: boolean
  keepalive?: number
  cleanSession?: boolean
  connectTimeout?: number
  autoResub?: boolean
  description?: string
}

export interface CertPick {
  name: string
  content: string
}

export interface Subscription {
  id: string
  connectionId: string
  topic: string
  qos: number
  /** 历史留档色（UI 已改为两态色，不再消费） */
  color: string
  createdAt: number
  /** false = 已退订的历史记录，可一键重新订阅 */
  active: boolean
  /** 别名备注（订阅列表展示用；空串 = 未设置） */
  alias: string
}

export interface MessageRecord {
  id: number
  connectionId: string
  /** 0 = received, 1 = published */
  direction: 0 | 1
  topic: string
  qos: number
  retain: boolean
  payload: string
  payloadBinary: boolean
  ts: number
  /** 0 = 手动/普通，1 = 定时引擎自动发送（气泡带自动标记） */
  origin: 0 | 1
}

/** 调度类型（与 Rust schedule.rs 对应） */
export type ScheduleKind = 'interval' | 'daily' | 'once' | 'cron'

/** 定时发送规则（schedCfg 为 JSON 字符串，语义见 schedule.rs） */
export interface ScheduledRule {
  id: number
  connectionId: string
  name: string
  topic: string
  payload: string
  qos: number
  retain: boolean
  schedKind: ScheduleKind
  schedCfg: string
  enabled: boolean
  /** 引擎维护：下一次触发（null = 已停用/不再触发） */
  nextFireTs: number | null
  /** 已成功发送次数 */
  runCount: number
  createdAt: number
  updatedAt: number
}

/** 规则 + 最近一次运行结果（面板"上次结果"栏） */
export interface RuleInfo extends ScheduledRule {
  lastRunTs?: number
  lastStatus?: 'ok' | 'error' | 'skipped'
  lastDetail?: string
}

/** 新建/编辑规则的输入（id 缺省 = 新建） */
export interface RuleSaveInput {
  id?: number
  connectionId: string
  name: string
  topic: string
  payload: string
  qos: number
  retain: boolean
  schedKind: ScheduleKind
  schedCfg: string
  enabled: boolean
}

export interface PublishRecord {
  id: number
  topic: string
  qos: number
  retain: boolean
  payload: string
  ts: number
  pinned: boolean
  /** 别名备注（发布历史列表展示用；空串 = 未设置） */
  alias: string
  /** 收藏分组 id（0 = 未分组；取消收藏后保留分组记忆，重新收藏自动回原组） */
  groupId: number
}

/** 发布记录收藏分组（每连接独立） */
export interface PublishGroup {
  id: number
  name: string
}

/** 应用内环境变量（发布消息时可作动态值 ${env.key} 插入） */
export interface EnvVar {
  id: number
  key: string
  value: string
}

export interface UpdateInfo {
  currentVersion: string
  latestVersion: string
  notes: string
  assetName: string
  downloadUrl: string
  assetSize: number
}

export interface DownloadProgress {
  received: number
  total: number
}

export interface AppSettings {
  theme: 'light' | 'dark'
  lang: 'zh' | 'en'
  maxMessagesInMemory: number
  autoResub: boolean
}

export type ConnStatus = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'disconnected' | 'error'

export interface ConnStatusEvent {
  id: string
  status: ConnStatus
  error: string | null
}

export interface MessageBatchEvent {
  connectionId: string
  items: MessageRecord[]
}

/** 导出格式 */
export type ExportFormat = 'jsonl' | 'json' | 'csv'

/** 条件查询消息的结果（totalExact=false 时 total 触及计数上限，仅表示"至少这么多"） */
export interface MessageSearchPage {
  items: MessageRecord[]
  total: number
  totalExact: boolean
}

/** 导出结果；前端收到 null 表示用户取消了保存对话框 */
export interface ExportResult {
  path: string
  count: number
}
