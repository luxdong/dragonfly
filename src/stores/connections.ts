import { defineStore } from 'pinia'
import { api, events } from '../api'
import { resolveDynamicValues } from '../dynValues'
import { useI18n } from '../i18n'
import { topicMatch } from '../mqttTopic'
import type {
  ConnStatus,
  ConnectionInput,
  ConnectionProfile,
  ExportFormat,
  MessageRecord,
  PublishGroup,
  PublishRecord,
  RuleInfo,
  RuleSaveInput,
  Subscription,
} from '../types'
import { useAppStore } from './app'

/** 订阅两态色：绿 = 已订阅，灰 = 未订阅（与 --success / --idle 同步，见 src/colors.ts） */
export const SUB_DOT_ACTIVE = '#00b17e'
export const SUB_DOT_INACTIVE = '#9aa4ad'

/** 每连接的筛选/搜索态：历史走 DB 条件查询分页，新到消息实时匹配追加（保持自动滚动） */
interface SearchState {
  topic: string
  payload: string
  /** 时间范围（Unix 毫秒，0 = 不限；双端均含） */
  fromTs: number
  toTs: number
  /** null = 未进入筛选态（展示内存实时流） */
  results: MessageRecord[] | null
  /** 匹配总数（不受分页影响；可能触及计数上限） */
  total: number
  /** total 是否为真实总数（false = 触及上限，徽标显示 "N+"） */
  totalExact: boolean
  hasEarlier: boolean
  /** 竞态守卫：只采纳最新一次查询 */
  seq: number
}

function defaultSearch(): SearchState {
  return {
    topic: '',
    payload: '',
    fromTs: 0,
    toTs: 0,
    results: null,
    total: 0,
    totalExact: true,
    hasEarlier: false,
    seq: 0,
  }
}

/** 筛选防抖定时器（非响应式，模块级） */
const filterTimers: Record<string, number> = {}

const HISTORY_PAGE = 200

/** 与 db.rs SEARCH_COUNT_CAP 一致：计数封顶值，live 追加时不再增长 */
const SEARCH_COUNT_CAP = 20000

/** 筛选匹配（与 Rust MessageFilter 语义一致）：chip 通配符 + topic/payload 子串 + 时间范围，AND，不分大小写 */
function matchesFilter(m: MessageRecord, chip: string, s: { topic: string; payload: string; fromTs: number; toTs: number }): boolean {
  if (chip && !topicMatch(chip, m.topic)) return false
  const t = s.topic.trim().toLowerCase()
  if (t && !m.topic.toLowerCase().includes(t)) return false
  const p = s.payload.trim().toLowerCase()
  if (p && !m.payload.toLowerCase().includes(p)) return false
  if (s.fromTs !== 0 && m.ts < s.fromTs) return false
  if (s.toTs !== 0 && m.ts > s.toTs) return false
  return true
}

export const useConnStore = defineStore('connections', {
  state: () => ({
    profiles: [] as ConnectionProfile[],
    activeId: null as string | null,
    statuses: {} as Record<string, ConnStatus>,
    statusErrors: {} as Record<string, string>,
    messages: {} as Record<string, MessageRecord[]>,
    subs: {} as Record<string, Subscription[]>,
    hasEarlier: {} as Record<string, boolean>,
    /** 每连接的主题筛选（点击订阅项设置，空串 = 不过滤） */
    topicFilters: {} as Record<string, string>,
    /** 每连接的筛选/搜索态 */
    searches: {} as Record<string, SearchState>,
    loadingSearch: false,
    /** 每连接的发布历史（常驻面板数据源） */
    publishHistory: {} as Record<string, PublishRecord[]>,
    /** 每连接的收藏分组（发布历史面板分组段数据源） */
    publishGroups: {} as Record<string, PublishGroup[]>,
    /** 每连接的定时发送规则（抽屉与编辑弹窗数据源） */
    rules: {} as Record<string, RuleInfo[]>,
    /** 未读消息数：仅累计非当前选中连接收到的新消息，选中即清零 */
    unread: {} as Record<string, number>,
    /** 发布栏草稿（PublishBar 与放大编辑层共享同一份） */
    draft: { topic: '', qos: 0, retain: false, payload: '' },
    /** 放大编辑层是否打开（覆盖消息列表区域，左栏保持可见） */
    pubExpanded: false,
    loadingHistory: false,
    eventsInited: false,
  }),
  getters: {
    activeProfile(state): ConnectionProfile | null {
      return state.profiles.find((p) => p.id === state.activeId) ?? null
    },
    activeStatus(state): ConnStatus {
      return this.activeId ? state.statuses[this.activeId] ?? 'idle' : 'idle'
    },
    activeMessages(state): MessageRecord[] {
      return this.activeId ? state.messages[this.activeId] ?? [] : []
    },
    /** 当前连接的全部订阅记录（活跃在前、历史在后，各按创建序）；开关切换后靠重排保持有序 */
    connSubs(state): Subscription[] {
      const arr = this.activeId ? state.subs[this.activeId] ?? [] : []
      return [...arr].sort((a, b) => Number(b.active) - Number(a.active))
    },
    activeTopicFilter(state): string {
      return this.activeId ? state.topicFilters[this.activeId] ?? '' : ''
    },
    /** 当前连接是否存在生效筛选（chip、topic/payload 文本条件或时间范围） */
    filterActive(state): boolean {
      if (!this.activeId) return false
      const s = state.searches[this.activeId]
      return (
        !!s &&
        (s.topic !== '' ||
          s.payload !== '' ||
          s.fromTs !== 0 ||
          s.toTs !== 0 ||
          (state.topicFilters[this.activeId] ?? '') !== '')
      )
    },
    activeSearch(state): SearchState | null {
      return this.activeId ? state.searches[this.activeId] ?? null : null
    },
    /** 消息条数徽标：筛选态 = 匹配总数（可能触及计数上限），否则 = 内存实时流长度 */
    activeCount(): number {
      if (this.filterActive) return this.activeSearch?.total ?? 0
      return this.activeMessages.length
    },
    /** 筛选态匹配总数是否精确（false = 大库计数封顶，徽标显示 "N+"） */
    activeCountExact(): boolean {
      if (this.filterActive) return this.activeSearch?.totalExact ?? true
      return true
    },
  },
  actions: {
    async init() {
      if (this.eventsInited) return
      this.eventsInited = true
      await this.loadProfiles()
      events.onConnStatus((ev) => {
        this.statuses[ev.id] = ev.status
        this.statusErrors[ev.id] = ev.error ?? ''
        if (ev.status !== 'connected' && ev.error) {
          useAppStore().toast(ev.error, 'error')
        }
      })
      events.onMessages((ev) => {
        const arr = this.messages[ev.connectionId] ?? (this.messages[ev.connectionId] = [])
        arr.push(...ev.items)
        this.trimMemory(ev.connectionId)
        if (ev.connectionId !== this.activeId) {
          this.unread[ev.connectionId] = (this.unread[ev.connectionId] ?? 0) + ev.items.length
        }
        // 筛选态：匹配的新消息实时追加进查询结果（保持自动滚动），未匹配的不打扰
        const s = this.searches[ev.connectionId]
        if (!s || !s.results) return
        const chip = this.topicFilters[ev.connectionId] ?? ''
        if (!chip && !s.topic && !s.payload && s.fromTs === 0 && s.toTs === 0) return
        const fresh = ev.items.filter((m) => matchesFilter(m, chip, s))
        if (fresh.length === 0) return
        s.results.push(...fresh)
        const max = useAppStore().settings.maxMessagesInMemory
        if (s.results.length > max) s.results.splice(0, s.results.length - max)
        if (s.totalExact) s.total += fresh.length
        else s.total = Math.min(SEARCH_COUNT_CAP, s.total + fresh.length)
      })
    },
    trimMemory(connectionId: string) {
      const max = useAppStore().settings.maxMessagesInMemory
      const arr = this.messages[connectionId]
      if (arr && arr.length > max) {
        this.messages[connectionId] = arr.slice(arr.length - max)
      }
    },
    async loadProfiles() {
      try {
        this.profiles = await api.connectionList()
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      }
    },
    async select(id: string | null) {
      this.activeId = id
      if (!id) return
      this.unread[id] = 0
      // 文本/时间筛选条件不跨连接保留（chip 条件按连接记忆）
      const s = this.ensureSearch(id)
      s.topic = ''
      s.payload = ''
      s.fromTs = 0
      s.toTs = 0
      s.results = null
      s.seq++ // 使在途查询失效
      if (this.messages[id] === undefined) await this.loadHistory(id)
      if (this.subs[id] === undefined) {
        try {
          this.subs[id] = await api.subscriptionList(id)
        } catch (e) {
          useAppStore().toast(String(e), 'error')
        }
      }
      if (this.publishHistory[id] === undefined) await this.loadPublishHistory(id)
      if (this.publishGroups[id] === undefined) await this.loadPublishGroups(id)
      // 定时任务列表：轻量查询，切换连接时总是刷新（抽屉打开即用最新数据）
      await this.loadRules(id)
      // chip 筛选仍生效时直接进入查询态
      if (this.topicFilters[id]) void this.runSearch(id)
    },
    async loadHistory(id: string, before?: number) {
      if (this.loadingHistory) return
      this.loadingHistory = true
      try {
        const items = await api.messageList(id, before, 200)
        this.hasEarlier[id] = items.length === 200
        if (before === undefined) {
          // 最新一页，正序放置
          this.messages[id] = items.slice().reverse()
        } else {
          const arr = this.messages[id] ?? (this.messages[id] = [])
          arr.unshift(...items.slice().reverse())
        }
        this.trimMemory(id)
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      } finally {
        this.loadingHistory = false
      }
    },
    async saveConnection(input: ConnectionInput) {
      // 编辑运行中的连接：先断开，让新配置在下次连接时生效
      if (input.id) {
        const st = this.statuses[input.id]
        if (st === 'connected' || st === 'connecting' || st === 'reconnecting') {
          await api.disconnect(input.id).catch(() => undefined)
        }
      }
      const saved = await api.connectionSave(input)
      const idx = this.profiles.findIndex((p) => p.id === saved.id)
      if (idx >= 0) this.profiles[idx] = saved
      else this.profiles.unshift(saved)
      return saved
    },
    /** 复制连接配置生成新连接（clientId 重新生成，避免与原连接冲突） */
    async duplicateConnection(id: string) {
      const src = this.profiles.find((p) => p.id === id)
      if (!src) return null
      const { t } = useI18n()
      const saved = await api.connectionSave({
        name: `${src.name}-${t('conn.copySuffix')}`,
        clientId: `dragonfly-${Math.random().toString(16).slice(2, 10)}`,
        host: src.host,
        port: src.port,
        username: src.username,
        password: src.password,
        protocol: src.protocol,
        wsPath: src.wsPath,
        protocolVersion: src.protocolVersion,
        sslInsecure: src.sslInsecure,
        ca: src.ca,
        caName: src.caName,
        clientCert: src.clientCert,
        clientCertName: src.clientCertName,
        clientKey: src.clientKey,
        clientKeyName: src.clientKeyName,
        willTopic: src.willTopic,
        willPayload: src.willPayload,
        willQos: src.willQos,
        willRetain: src.willRetain,
        keepalive: src.keepalive,
        cleanSession: src.cleanSession,
        connectTimeout: src.connectTimeout,
        autoResub: src.autoResub,
        description: src.description,
      })
      this.profiles.unshift(saved)
      return saved
    },
    async removeConnection(id: string) {
      await api.connectionDelete(id)
      this.profiles = this.profiles.filter((p) => p.id !== id)
      delete this.messages[id]
      delete this.subs[id]
      delete this.statuses[id]
      delete this.hasEarlier[id]
      delete this.topicFilters[id]
      delete this.searches[id]
      delete this.publishHistory[id]
      delete this.publishGroups[id]
      delete this.unread[id]
      if (this.activeId === id) this.activeId = null
    },
    async connect(id: string) {
      try {
        this.statuses[id] = 'connecting'
        await api.connect(id)
      } catch (e) {
        this.statuses[id] = 'error'
        this.statusErrors[id] = String(e)
        useAppStore().toast(String(e), 'error')
      }
    },
    async disconnect(id: string) {
      try {
        await api.disconnect(id)
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      }
    },
    /** 输入框添加订阅：命中未订阅的历史记录则激活并覆盖 QoS，否则新建记录 */
    /** 连接任务是否在跑：connecting/reconnecting 期间在线订阅/退订可下发（rumqttc 会排队到重连后生效） */
    isTaskRunning(id: string) {
      const st = this.statuses[id]
      return st === 'connected' || st === 'connecting' || st === 'reconnecting'
    },
    async addSubscription(connectionId: string, topic: string, qos: number) {
      const t = topic.trim()
      if (!t) return
      const arr = this.subs[connectionId] ?? (this.subs[connectionId] = [])
      const existing = arr.find((s) => s.topic === t)
      if (existing) {
        if (existing.active) {
          useAppStore().toast('topic already subscribed', 'info')
          return
        }
        await this.setSubscriptionActive(connectionId, existing, true, qos)
        return
      }
      const sub = await api.subscriptionAdd(connectionId, t, qos)
      arr.push(sub)
      // 任务在跑则立即在线订阅（重连时 Rust 侧会按 live 订阅表自动恢复）
      if (this.isTaskRunning(connectionId)) {
        try {
          await api.subscribeLive(connectionId, t, qos)
        } catch (e) {
          useAppStore().toast(String(e), 'error')
        }
      }
    },
    /** 开关切换订阅态：on = 订阅（在线时 live subscribe），off = 退订但保留记录；qos 缺省不改动 */
    async setSubscriptionActive(connectionId: string, sub: Subscription, active: boolean, qos?: number) {
      await api.subscriptionSetActive(sub.id, active, qos)
      sub.active = active
      if (qos !== undefined) sub.qos = qos
      if (this.isTaskRunning(connectionId)) {
        try {
          if (active) await api.subscribeLive(connectionId, sub.topic, sub.qos)
          else await api.unsubscribeLive(connectionId, sub.topic)
        } catch (e) {
          useAppStore().toast(String(e), 'error')
        }
      }
    },
    /** 设置订阅别名备注（空串 = 清除；仅展示用，无需 live 操作） */
    async renameSubscription(sub: Subscription, alias: string) {
      const v = alias.trim()
      await api.subscriptionRename(sub.id, v)
      sub.alias = v
    },
    /** 彻底删除历史记录（调用方负责先退订） */
    async deleteSubscriptionRecord(sub: Subscription) {
      await api.subscriptionDelete(sub.id)
      const arr = this.subs[sub.connectionId]
      if (arr) this.subs[sub.connectionId] = arr.filter((s) => s.id !== sub.id)
    },
    async publish(input: {
      connectionId: string
      topic: string
      qos: number
      retain: boolean
      payload: string
      /** 动态值场景：发布历史落模板原文，实际发送用解析值 */
      historyTopic?: string
      historyPayload?: string
    }) {
      await api.publish(input)
    },
    /** 点击订阅项切换主题筛选；传入当前筛选则取消 */
    toggleTopicFilter(id: string, topic: string) {
      const cur = this.topicFilters[id] ?? ''
      this.topicFilters[id] = cur === topic ? '' : topic
      this.scheduleSearch(id)
    },
    clearTopicFilter(id: string) {
      this.topicFilters[id] = ''
      this.scheduleSearch(id)
    },
    ensureSearch(id: string): SearchState {
      if (!this.searches[id]) this.searches[id] = defaultSearch()
      return this.searches[id]
    },
    /** 任一筛选条件变化后的统一入口：防抖查询，条件全空则退出筛选态 */
    scheduleSearch(id: string) {
      const s = this.ensureSearch(id)
      clearTimeout(filterTimers[id])
      const chip = this.topicFilters[id] ?? ''
      if (!s.topic && !s.payload && s.fromTs === 0 && s.toTs === 0 && !chip) {
        s.results = null
        return
      }
      filterTimers[id] = window.setTimeout(() => void this.runSearch(id), 250)
    },
    /** 更新 topic/payload 文本筛选条件 */
    setFilterText(id: string, patch: { topic?: string; payload?: string }) {
      const s = this.ensureSearch(id)
      if (patch.topic !== undefined) s.topic = patch.topic
      if (patch.payload !== undefined) s.payload = patch.payload
      this.scheduleSearch(id)
    },
    /** 更新时间范围筛选条件（毫秒时间戳，0 = 不限） */
    setFilterTime(id: string, patch: { from?: number; to?: number }) {
      const s = this.ensureSearch(id)
      if (patch.from !== undefined) s.fromTs = patch.from
      if (patch.to !== undefined) s.toTs = patch.to
      this.scheduleSearch(id)
    },
    /** 执行条件查询；before 缺省时取最新一页（并保留快照后实时追加的新消息） */
    async runSearch(id: string, before?: number) {
      const s = this.ensureSearch(id)
      const seq = ++s.seq
      this.loadingSearch = true
      try {
        const page = await api.messageSearch(
          id,
          {
            topicPattern: this.topicFilters[id] ?? '',
            topicLike: s.topic,
            payloadLike: s.payload,
            fromTs: s.fromTs,
            toTs: s.toTs,
          },
          before,
          HISTORY_PAGE,
        )
        if (seq !== s.seq) return // 已被更新的条件查询取代
        if (before === undefined) {
          const prev = s.results ?? []
          // 查询是快照：保留快照之后实时追加（且未包含在本页）的新消息，避免刚到的消息闪失。
          // 切换条件后 prev 还是旧条件的结果，必须按当前条件复核，否则上一个 topic 的消息会残留
          const chip = this.topicFilters[id] ?? ''
          const newest = page.items.length ? page.items[0].ts : 0
          const kept = prev.filter(
            (m) => m.ts > newest && !page.items.some((p) => p.id === m.id) && matchesFilter(m, chip, s),
          )
          s.results = [...page.items.slice().reverse(), ...kept]
          s.total = page.total
          // kept 属于计数快照之后才到达的消息，不在 page.total 里，补上（封顶后不再增长）
          if (kept.length) s.total = Math.min(SEARCH_COUNT_CAP, s.total + kept.length)
        } else {
          s.results = [...page.items.slice().reverse(), ...(s.results ?? [])]
          s.total = page.total
        }
        s.totalExact = page.totalExact
        s.hasEarlier = page.items.length === HISTORY_PAGE
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      } finally {
        if (seq === s.seq) this.loadingSearch = false
      }
    },
    /** 筛选态下的“加载更早” */
    async loadSearchEarlier(id: string) {
      const s = this.ensureSearch(id)
      const first = s.results?.[0]
      if (!first) return
      await this.runSearch(id, first.ts)
    },
    /** 按当前筛选条件导出消息（Rust 侧弹保存对话框，见 api.exportMessages） */
    async exportMessages(id: string, format: ExportFormat) {
      const { t } = useI18n()
      const s = this.searches[id]
      try {
        const res = await api.exportMessages({
          connectionId: id,
          topicPattern: this.topicFilters[id] ?? '',
          topicLike: s?.topic ?? '',
          payloadLike: s?.payload ?? '',
          fromTs: s?.fromTs ?? 0,
          toTs: s?.toTs ?? 0,
          format,
        })
        if (!res) return // 用户取消了保存对话框
        useAppStore().toast(t('msg.exportDone', { n: res.count, p: res.path }), 'success')
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      }
    },
    /** 切换连接时清空发布草稿 */
    resetDraft() {
      this.draft = { topic: '', qos: 0, retain: false, payload: '' }
      this.pubExpanded = false
    },
    /** 把一条记录回填到发布草稿 */
    applyDraft(record: PublishRecord) {
      this.draft.topic = record.topic
      this.draft.qos = record.qos
      this.draft.retain = record.retain
      this.draft.payload = record.payload
    },
    /** 格式化草稿 payload 为 JSON；失败 toast 并返回 false */
    formatDraftPayload(): boolean {
      const { t } = useI18n()
      try {
        this.draft.payload = JSON.stringify(JSON.parse(this.draft.payload), null, 2)
        return true
      } catch {
        useAppStore().toast(t('pub.invalidJson'), 'error')
        return false
      }
    },
    /**
     * 发布当前草稿；成功返回 true，失败已 toast。
     * topic/payload 中的动态值占位符在发送前解析（实际发送解析值，发布历史落模板原文）；
     * 引用了未定义的环境变量时中断发送并提示。
     */
    async sendDraft(): Promise<boolean> {
      const id = this.activeId
      if (!id || this.activeStatus !== 'connected' || !this.draft.topic.trim()) return false
      const { t } = useI18n()
      const app = useAppStore()
      const topic = resolveDynamicValues(this.draft.topic.trim(), app.envMap)
      const payload = resolveDynamicValues(this.draft.payload, app.envMap)
      const missing = [...topic.missingEnv, ...payload.missingEnv.filter((k) => !topic.missingEnv.includes(k))]
      if (missing.length) {
        app.toast(t('dyn.missingEnv', { names: missing.join(', ') }), 'error')
        return false
      }
      try {
        await this.publish({
          connectionId: id,
          topic: topic.text,
          qos: this.draft.qos,
          retain: this.draft.retain,
          payload: payload.text,
          historyTopic: this.draft.topic.trim(),
          historyPayload: this.draft.payload,
        })
        // 发布记录由 Rust 侧落库，刷新常驻面板
        await this.loadPublishHistory(id)
        return true
      } catch (e) {
        app.toast(String(e), 'error')
        return false
      }
    },
    openPubExpanded() {
      this.pubExpanded = true
    },
    closePubExpanded() {
      this.pubExpanded = false
    },
    async loadPublishHistory(id: string) {
      try {
        this.publishHistory[id] = await api.publishHistoryList(id)
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      }
    },
    async loadRules(id: string) {
      try {
        this.rules[id] = await api.ruleList(id)
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      }
    },
    /** 保存规则（新建/编辑），成功后原地更新列表并返回最新 info */
    async saveRule(input: RuleSaveInput): Promise<RuleInfo | null> {
      try {
        const info = await api.ruleSave(input)
        const arr = this.rules[input.connectionId] ?? (this.rules[input.connectionId] = [])
        const i = arr.findIndex((r) => r.id === info.id)
        if (i === -1) arr.push(info)
        else arr[i] = info
        return info
      } catch (e) {
        useAppStore().toast(String(e), 'error')
        return null
      }
    },
    async deleteRule(id: number, connectionId: string) {
      try {
        await api.ruleDelete(id)
        const arr = this.rules[connectionId]
        if (arr) this.rules[connectionId] = arr.filter((r) => r.id !== id)
        return true
      } catch (e) {
        useAppStore().toast(String(e), 'error')
        return false
      }
    },
    /** 启停规则（开关切换；后端同时通知引擎 ReloadRules） */
    async toggleRule(id: number, connectionId: string, enabled: boolean) {
      try {
        const info = await api.ruleSetEnabled(id, enabled)
        const arr = this.rules[connectionId]
        if (arr) {
          const i = arr.findIndex((r) => r.id === id)
          if (i !== -1) arr[i] = info
        }
        return true
      } catch (e) {
        useAppStore().toast(String(e), 'error')
        return false
      }
    },
    async togglePublishPinned(id: string, record: PublishRecord) {
      const next = !record.pinned
      await api.publishHistorySetPinned(record.id, next)
      record.pinned = next
      void id
    },
    /** 设置发布记录别名备注（空串 = 清除；原地改对象，无需重拉列表） */
    async renamePublishHistory(record: PublishRecord, alias: string) {
      const v = alias.trim()
      await api.publishHistoryRename(record.id, v)
      record.alias = v
    },
    /** 编辑发布记录内容（收藏的 topic/payload 手工修订；原地改对象，分组/搜索视图自动跟随） */
    async editPublishHistory(record: PublishRecord, topic: string, payload: string) {
      await api.publishHistoryEdit(record.id, topic, payload)
      record.topic = topic
      record.payload = payload
    },
    async clearPublishHistory(id: string) {
      await api.publishHistoryClear(id)
      const arr = this.publishHistory[id]
      if (arr) this.publishHistory[id] = arr.filter((r) => r.pinned)
    },
    async loadPublishGroups(id: string) {
      try {
        this.publishGroups[id] = await api.publishGroupList(id)
      } catch (e) {
        useAppStore().toast(String(e), 'error')
      }
    },
    /** 新建收藏分组，成功返回新分组（失败返回 null） */
    async createPublishGroup(id: string, name: string): Promise<PublishGroup | null> {
      try {
        const g = await api.publishGroupCreate(id, name.trim())
        const arr = this.publishGroups[id] ?? (this.publishGroups[id] = [])
        arr.push(g)
        return g
      } catch (e) {
        useAppStore().toast(String(e), 'error')
        return null
      }
    },
    /** 分组改名（原地改对象，无需重拉列表） */
    async renamePublishGroup(group: PublishGroup, name: string) {
      const v = name.trim()
      await api.publishGroupRename(group.id, v)
      group.name = v
    },
    /** 删除分组：组内记录回到未分组收藏（pinned 保留），本地同步归零 group_id */
    async deletePublishGroup(id: string, group: PublishGroup) {
      await api.publishGroupDelete(group.id)
      const arr = this.publishGroups[id]
      if (arr) this.publishGroups[id] = arr.filter((g) => g.id !== group.id)
      for (const r of this.publishHistory[id] ?? []) {
        if (r.groupId === group.id) r.groupId = 0
      }
    },
    /** 整组复制：以 newName 新建分组，源组收藏各复制一份（分组表追加，记录整组重拉） */
    async copyPublishGroup(id: string, group: PublishGroup, newName: string): Promise<PublishGroup | null> {
      try {
        const g = await api.publishGroupCopy(group.id, newName.trim())
        const arr = this.publishGroups[id] ?? (this.publishGroups[id] = [])
        arr.push(g)
        await this.loadPublishHistory(id)
        return g
      } catch (e) {
        useAppStore().toast(String(e), 'error')
        return null
      }
    },
    /** 拖拽归组：拖入分组 = 收藏 + 归组，拖回「收藏」= 仅收藏（groupId 传 null；原地改对象） */
    async movePublishHistoryToGroup(record: PublishRecord, groupId: number | null) {
      await api.publishHistoryMoveToGroup(record.id, groupId)
      record.pinned = true
      record.groupId = groupId ?? 0
    },
    async clearMessages(id: string) {
      await api.messageClear(id)
      this.messages[id] = []
      this.hasEarlier[id] = false
      const s = this.searches[id]
      if (s) {
        s.results = []
        s.total = 0
        s.hasEarlier = false
      }
    },
  },
})
