import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type {
  AppSettings,
  CertPick,
  ConnStatusEvent,
  ConnectionInput,
  ConnectionProfile,
  DownloadProgress,
  EnvVar,
  ExportFormat,
  ExportResult,
  MessageBatchEvent,
  MessageRecord,
  MessageSearchPage,
  PublishGroup,
  PublishRecord,
  RuleInfo,
  RuleSaveInput,
  Subscription,
  UpdateInfo,
} from './types'

export const api = {
  connectionList: () => invoke<ConnectionProfile[]>('connection_list'),
  connectionSave: (input: ConnectionInput) => invoke<ConnectionProfile>('connection_save', { input }),
  connectionDelete: (id: string) => invoke<void>('connection_delete', { id }),

  subscriptionList: (connectionId: string) => invoke<Subscription[]>('subscription_list', { connectionId }),
  subscriptionAdd: (connectionId: string, topic: string, qos: number) =>
    invoke<Subscription>('subscription_add', { connectionId, topic, qos }),
  subscriptionSetActive: (id: string, active: boolean, qos?: number) =>
    invoke<void>('subscription_set_active', { id, active, qos: qos ?? null }),
  subscriptionRename: (id: string, alias: string) => invoke<void>('subscription_rename', { id, alias }),
  subscriptionDelete: (id: string) => invoke<void>('subscription_delete', { id }),

  connect: (id: string) => invoke<void>('connect', { id }),
  disconnect: (id: string) => invoke<void>('disconnect', { id }),
  subscribeLive: (connectionId: string, topic: string, qos: number) =>
    invoke<void>('subscribe_live', { connectionId, topic, qos }),
  unsubscribeLive: (connectionId: string, topic: string) =>
    invoke<void>('unsubscribe_live', { connectionId, topic }),
  publish: (input: {
    connectionId: string
    topic: string
    qos: number
    retain: boolean
    payload: string
    /** 发布历史落库的模板原文（动态值替换场景），不传 = 落实际值 */
    historyTopic?: string
    historyPayload?: string
  }) => invoke<void>('publish', { input }),

  messageList: (connectionId: string, before?: number, limit?: number) =>
    invoke<MessageRecord[]>('message_list', { connectionId, before: before ?? null, limit: limit ?? 200 }),
  messageClear: (connectionId: string) => invoke<void>('message_clear', { connectionId }),

  /** 条件查询消息：chip 通配符 + topic/payload 子串 + 时间范围，条件间 AND，空串/0 条件不参与 */
  messageSearch: (
    connectionId: string,
    filter: { topicPattern?: string; topicLike?: string; payloadLike?: string; fromTs?: number; toTs?: number },
    before?: number,
    limit?: number,
  ) =>
    invoke<MessageSearchPage>('message_search', {
      connectionId,
      topicPattern: filter.topicPattern || null,
      topicLike: filter.topicLike || null,
      payloadLike: filter.payloadLike || null,
      fromTs: filter.fromTs || null,
      toTs: filter.toTs || null,
      before: before ?? null,
      limit: limit ?? 200,
    }),

  /** 按当前筛选条件导出消息；返回 null 表示用户取消了保存对话框 */
  exportMessages: (args: {
    connectionId: string
    topicPattern?: string
    topicLike?: string
    payloadLike?: string
    fromTs?: number
    toTs?: number
    format: ExportFormat
  }) =>
    invoke<ExportResult | null>('export_messages', {
      connectionId: args.connectionId,
      topicPattern: args.topicPattern || null,
      topicLike: args.topicLike || null,
      payloadLike: args.payloadLike || null,
      fromTs: args.fromTs || null,
      toTs: args.toTs || null,
      format: args.format,
    }),

  pickCertFile: () => invoke<CertPick | null>('pick_cert_file'),

  publishHistoryList: (connectionId: string, limit?: number) =>
    invoke<PublishRecord[]>('publish_history_list', { connectionId, limit: limit ?? 200 }),
  publishHistorySetPinned: (id: number, pinned: boolean) =>
    invoke<void>('publish_history_set_pinned', { id, pinned }),
  /** 设置发布记录别名备注（空串 = 清除） */
  publishHistoryRename: (id: number, alias: string) => invoke<void>('publish_history_rename', { id, alias }),
  /** 编辑发布记录内容（收藏的 topic/payload 手工修订；后端校验 topic 非空且禁通配符） */
  publishHistoryEdit: (id: number, topic: string, payload: string) =>
    invoke<void>('publish_history_edit', { id, topic, payload }),
  publishHistoryClear: (connectionId: string) => invoke<void>('publish_history_clear', { connectionId }),

  publishGroupList: (connectionId: string) => invoke<PublishGroup[]>('publish_group_list', { connectionId }),
  publishGroupCreate: (connectionId: string, name: string) =>
    invoke<PublishGroup>('publish_group_create', { connectionId, name }),
  publishGroupRename: (id: number, name: string) => invoke<void>('publish_group_rename', { id, name }),
  publishGroupDelete: (id: number) => invoke<void>('publish_group_delete', { id }),
  /** 整组复制：以新名新建分组，源组内所有收藏各复制一份挂到新组 */
  publishGroupCopy: (id: number, name: string) => invoke<PublishGroup>('publish_group_copy', { id, name }),
  /** 拖拽归组：拖入分组 = 收藏 + 归组；拖回「收藏」= 仅收藏（groupId 传 null） */
  publishHistoryMoveToGroup: (id: number, groupId: number | null) =>
    invoke<void>('publish_history_move_to_group', { id, groupId }),

  settingsGet: () => invoke<AppSettings>('settings_get'),
  settingsSet: (patch: Partial<AppSettings>) => invoke<AppSettings>('settings_set', { patch }),

  envVarList: () => invoke<EnvVar[]>('env_var_list'),
  envVarAdd: (key: string, value: string) => invoke<EnvVar>('env_var_add', { key, value }),
  envVarUpdate: (id: number, key: string, value: string) => invoke<void>('env_var_update', { id, key, value }),
  envVarDelete: (id: number) => invoke<void>('env_var_delete', { id }),

  ruleList: (connectionId: string) => invoke<RuleInfo[]>('rule_list', { connectionId }),
  ruleSave: (input: RuleSaveInput) => invoke<RuleInfo>('rule_save', { input }),
  ruleDelete: (id: number) => invoke<void>('rule_delete', { id }),
  ruleSetEnabled: (id: number, enabled: boolean) => invoke<RuleInfo>('rule_set_enabled', { id, enabled }),

  currentVersion: () => invoke<string>('current_version'),
  checkUpdate: () => invoke<UpdateInfo | null>('check_update'),
  downloadUpdate: (info: UpdateInfo) => invoke<string>('download_update', { info }),
  installUpdate: (filePath: string) => invoke<void>('install_update', { filePath }),
}

export const updateEvents = {
  onProgress: (cb: (p: DownloadProgress) => void): Promise<UnlistenFn> =>
    listen<DownloadProgress>('update-progress', (e) => cb(e.payload)),
}

export const events = {
  onConnStatus: (handler: (ev: ConnStatusEvent) => void): Promise<UnlistenFn> =>
    listen<ConnStatusEvent>('conn-status', (e) => handler(e.payload)),
  onMessages: (handler: (ev: MessageBatchEvent) => void): Promise<UnlistenFn> =>
    listen<MessageBatchEvent>('messages', (e) => handler(e.payload)),
}
