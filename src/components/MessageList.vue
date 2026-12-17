<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from '../i18n'
import { jsonHighlightHtml, looksLikeJson } from '../jsonHighlight'
import { topicMatch } from '../mqttTopic'
import { useAppStore } from '../stores/app'
import { useConnStore, SUB_DOT_ACTIVE, SUB_DOT_INACTIVE } from '../stores/connections'
import type { ExportFormat, MessageRecord } from '../types'
import MessageDetail from './MessageDetail.vue'
import VirtualList from './VirtualList.vue'

const { t } = useI18n()
const appStore = useAppStore()
const connStore = useConnStore()

const selected = ref<MessageRecord | null>(null)
const detailVisible = ref(false)
const atTop = ref(false)
const exportOpen = ref(false)
const timeOpen = ref(false)
interface VirtualListHandle {
  scrollToBottom: () => void
  scrollBy: (delta: number) => void
}
const listRef = ref<VirtualListHandle | null>(null)

const ITEM_HEIGHT = 96

const filterActive = computed(() => connStore.filterActive)
const searchState = computed(() => connStore.activeSearch)
const listItems = computed(() => (filterActive.value ? searchState.value?.results ?? [] : connStore.activeMessages))
const total = computed(() => connStore.activeCount)
const countExact = computed(() => connStore.activeCountExact)
const topicQ = computed(() => searchState.value?.topic.trim() ?? '')
const payloadQ = computed(() => searchState.value?.payload.trim() ?? '')
/** 时间范围筛选是否生效（按钮高亮依据） */
const timeActive = computed(() => {
  const s = searchState.value
  return !!s && (s.fromTs !== 0 || s.toTs !== 0)
})
const loading = computed(() => connStore.loadingHistory || connStore.loadingSearch)

// 筛选输入框（条件存在 store，切换连接时由 store 清空）
const topicText = computed({
  get: () => searchState.value?.topic ?? '',
  set: (v: string) => {
    if (connStore.activeId) connStore.setFilterText(connStore.activeId, { topic: v })
  },
})
const payloadText = computed({
  get: () => searchState.value?.payload ?? '',
  set: (v: string) => {
    if (connStore.activeId) connStore.setFilterText(connStore.activeId, { payload: v })
  },
})

const liveHasEarlier = computed(() =>
  connStore.activeId ? connStore.hasEarlier[connStore.activeId] ?? false : false,
)
const hasEarlier = computed(() =>
  filterActive.value ? searchState.value?.hasEarlier ?? false : liveHasEarlier.value,
)

// 无筛选时导出按钮也不能误禁：内存为 0 但库里还有更早消息时仍允许导出
const exportDisabled = computed(() => (filterActive.value ? total.value === 0 : total.value === 0 && !liveHasEarlier.value))

function clearFilter() {
  const id = connStore.activeId
  if (id) connStore.clearTopicFilter(id)
}

function openDetail(m: MessageRecord) {
  selected.value = m
  detailVisible.value = true
}

function fmtTime(ts: number) {
  const d = new Date(ts)
  const ms = String(d.getMilliseconds()).padStart(3, '0')
  return d.toLocaleTimeString('zh-CN', { hour12: false }) + '.' + ms
}

/** 两态色：绿 = 匹配任一活跃订阅（含通配符），灰 = 不在订阅范围（含已退订主题的历史消息） */
function subColor(topic: string): string {
  for (const s of connStore.connSubs) {
    if (s.active && topicMatch(s.topic, topic)) return SUB_DOT_ACTIVE
  }
  return SUB_DOT_INACTIVE
}

async function loadEarlier() {
  const id = connStore.activeId
  if (!id) return
  const before = filterActive.value
    ? searchState.value?.results?.[0]?.ts
    : connStore.messages[id]?.[0]?.ts
  if (before === undefined) return
  const beforeCount = listItems.value.length
  if (filterActive.value) await connStore.loadSearchEarlier(id)
  else await connStore.loadHistory(id, before)
  // prepend 后保持视口锚点
  const delta = (listItems.value.length - beforeCount) * ITEM_HEIGHT
  if (delta > 0) listRef.value?.scrollBy(delta)
}

async function clearAll() {
  const id = connStore.activeId
  if (!id) return
  if (!confirm(t('msg.clearConfirm'))) return
  try {
    await connStore.clearMessages(id)
    appStore.toast(t('msg.empty'), 'success')
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}

// ---------------------------------------------------------------- 匹配高亮

interface Seg {
  text: string
  hit: boolean
}

/** 把 text 按 query 的所有出现位置（不区分大小写）切成命中/未命中片段 */
function highlight(text: string, query: string): Seg[] {
  if (!query) return [{ text, hit: false }]
  const segs: Seg[] = []
  const lower = text.toLowerCase()
  const lq = query.toLowerCase()
  let from = 0
  for (;;) {
    const idx = lower.indexOf(lq, from)
    if (idx === -1) break
    if (idx > from) segs.push({ text: text.slice(from, idx), hit: false })
    segs.push({ text: text.slice(idx, idx + lq.length), hit: true })
    from = idx + lq.length
  }
  if (from < text.length) segs.push({ text: text.slice(from), hit: false })
  return segs
}

/** 气泡 payload 两行 clamp 的可见长度量级：超过即必然被裁掉 */
const PAYLOAD_SNIPPET_LEN = 200
/** 片段中命中点之前保留的字符数：保证 <mark> 落在第一行可见 */
const PAYLOAD_SNIPPET_BEFORE = 40

/**
 * 气泡 payload 预览。有筛选词且 payload 超长时（典型：一整行压缩 JSON），
 * 命中点深处会被两行 clamp 裁掉、看不到高亮，改为围绕首个命中截取片段展示。
 */
function displayPayload(m: MessageRecord, q: string): string {
  const short = m.payloadBinary ? `[binary] ${m.payload.slice(0, 80)}…` : m.payload
  if (!q) return short
  // 筛选匹配的是完整 payload（binary 亦以完整文本入库），从完整文本找首个命中
  const full = m.payloadBinary ? `[binary] ${m.payload}` : m.payload
  if (full.length <= PAYLOAD_SNIPPET_LEN) return full
  const idx = full.toLowerCase().indexOf(q.toLowerCase())
  if (idx === -1) return short
  const start = Math.max(0, idx - PAYLOAD_SNIPPET_BEFORE)
  const end = Math.min(full.length, start + PAYLOAD_SNIPPET_LEN)
  return (start > 0 ? '…' : '') + full.slice(start, end) + (end < full.length ? '…' : '')
}

/**
 * 气泡 JSON 渲染：类 JSON（非 binary）一律着色，payload 筛选词以 <mark> 内嵌叠加
 * （着色不因筛选关闭）；非 JSON 返回 null 回退模板分段渲染。气泡只有两行 clamp，
 * 无筛选词时对可见前缀 best-effort 着色；有筛选词时与纯文本路径同规则，
 * 超长 payload 围绕首个命中截取片段（displayPayload），保证 mark 落在可见区。
 */
const BUBBLE_TOKENIZE_LEN = 500
function bubblePayloadHtml(m: MessageRecord): string | null {
  if (m.payloadBinary || !looksLikeJson(m.payload)) return null
  const q = payloadQ.value
  const text = q ? displayPayload(m, q) : m.payload.slice(0, BUBBLE_TOKENIZE_LEN)
  return jsonHighlightHtml(text, q)
}

// ---------------------------------------------------------------- 时间范围筛选

/** Unix 毫秒 → datetime-local 值（本地时区，秒精度）；0 = 空串 */
function msToInput(ts: number): string {
  if (!ts) return ''
  const d = new Date(ts)
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

/**
 * datetime-local 是分段编辑控件，输入框不绑 :value（Vue 每次重渲染都会把 :value
 * 强制回写 DOM，即使 prop 未变——新消息上报触发重渲染时，已选/编辑中的时间会被
 * 旧值抹掉，表现为"时间筛选框被重置"）。改为面板打开时命令式写入 DOM：
 * Vue 不管理该值，重渲染与分段编辑都不会被打断，关闭重开再从 store 重取。
 */
const fromInput = ref<HTMLInputElement | null>(null)
const toInput = ref<HTMLInputElement | null>(null)

watch(timeOpen, async (open) => {
  if (!open) return
  await nextTick()
  if (fromInput.value) fromInput.value.value = msToInput(searchState.value?.fromTs ?? 0)
  if (toInput.value) toInput.value.value = msToInput(searchState.value?.toTs ?? 0)
})

function toggleTimePanel() {
  timeOpen.value = !timeOpen.value
}

function onTimeChange(which: 'from' | 'to', e: Event) {
  const id = connStore.activeId
  if (!id) return
  const v = (e.target as HTMLInputElement).value
  // 空值可能是分段编辑的中间态，忽略之（避免把已设好的时间抹掉）；清除走"清除"按钮
  if (!v) return
  const ms = new Date(v).getTime()
  if (Number.isNaN(ms)) return
  connStore.setFilterTime(id, which === 'from' ? { from: ms } : { to: ms })
}

function clearTime() {
  const id = connStore.activeId
  if (id) connStore.setFilterTime(id, { from: 0, to: 0 })
  timeOpen.value = false
}

// ---------------------------------------------------------------- 导出

async function doExport(format: ExportFormat) {
  exportOpen.value = false
  const id = connStore.activeId
  if (!id) return
  await connStore.exportMessages(id, format)
}
</script>

<template>
  <div class="msglist">
    <div class="msg-head">
      <span class="title">{{ t('msg.title') }}</span>
      <span class="badge">{{ countExact ? t('msg.count', { n: total }) : t('msg.countPlus', { n: total }) }}</span>
      <div v-if="connStore.activeTopicFilter" class="filter-chip" :title="connStore.activeTopicFilter">
        <span class="filter-topic">{{ connStore.activeTopicFilter }}</span>
        <button class="chip-x" @click="clearFilter">✕</button>
      </div>
      <input v-model="topicText" class="field-input f-topic" :placeholder="t('msg.filterTopic')" />
      <input v-model="payloadText" class="field-input f-payload" :placeholder="t('msg.filterPayload')" />
      <div class="time-wrap">
        <button
          class="btn btn-sm"
          :class="{ 'time-active': timeActive }"
          :title="t('msg.filterTime')"
          @click="toggleTimePanel"
        >
          {{ t('msg.time') }}
        </button>
        <div v-if="timeOpen" class="export-backdrop" @click="timeOpen = false"></div>
        <div v-if="timeOpen" class="time-menu">
          <label class="time-row">
            <span>{{ t('msg.timeFrom') }}</span>
            <input ref="fromInput" type="datetime-local" step="1" class="field-input" @change="onTimeChange('from', $event)" />
          </label>
          <label class="time-row">
            <span>{{ t('msg.timeTo') }}</span>
            <input ref="toInput" type="datetime-local" step="1" class="field-input" @change="onTimeChange('to', $event)" />
          </label>
          <button class="btn btn-sm time-clear" :disabled="!timeActive" @click="clearTime">
            {{ t('msg.timeClear') }}
          </button>
        </div>
      </div>
      <div class="export-wrap">
        <button class="btn btn-sm" :disabled="exportDisabled" @click="exportOpen = !exportOpen">
          {{ t('msg.export') }}
        </button>
        <div v-if="exportOpen" class="export-backdrop" @click="exportOpen = false"></div>
        <div v-if="exportOpen" class="export-menu">
          <button class="menu-item" @click="doExport('jsonl')">{{ t('msg.exportJsonl') }}</button>
          <button class="menu-item" @click="doExport('json')">{{ t('msg.exportJson') }}</button>
          <button class="menu-item" @click="doExport('csv')">{{ t('msg.exportCsv') }}</button>
        </div>
      </div>
      <button class="btn btn-sm" @click="listRef?.scrollToBottom()">⤓</button>
      <button class="btn btn-sm btn-danger" @click="clearAll">{{ t('msg.clear') }}</button>
    </div>

    <div class="msg-body">
      <div v-if="atTop && hasEarlier" class="load-earlier">
        <button class="btn btn-sm" :disabled="loading" @click="loadEarlier">
          {{ t('msg.loadEarlier') }}
        </button>
      </div>
      <VirtualList
        v-if="listItems.length > 0"
        ref="listRef"
        :items="listItems"
        :item-height="ITEM_HEIGHT"
        :item-key="(m: MessageRecord) => m.id"
        @top="(v) => (atTop = v)"
      >
        <template #item="{ item }">
          <div class="chat-item" :class="item.direction === 0 ? 'in' : 'out'">
            <div class="bubble" @click="openDetail(item)">
              <div class="bubble-head">
                <span class="dot" :style="{ background: subColor(item.topic) }" />
                <span class="b-topic" :title="item.topic"
                  ><template v-for="(seg, i) in highlight(item.topic, topicQ)" :key="i"
                    ><mark v-if="seg.hit" class="hl">{{ seg.text }}</mark
                    ><template v-else>{{ seg.text }}</template></template
                  ></span
                >
                <span class="badge">Q{{ item.qos }}</span>
                <span v-if="item.retain" class="badge retain">R</span>
                <span class="b-dir">{{ item.direction === 0 ? '↓' : '↑' }}</span>
                <span class="b-time">{{ fmtTime(item.ts) }}</span>
              </div>
              <div class="b-payload"
                ><span v-if="bubblePayloadHtml(item)" v-html="bubblePayloadHtml(item)"
                /><template v-else
                  ><template v-for="(seg, i) in highlight(displayPayload(item, payloadQ), payloadQ)" :key="i"
                    ><mark v-if="seg.hit" class="hl">{{ seg.text }}</mark
                    ><template v-else>{{ seg.text }}</template></template
                  ></template
                ></div
              >
            </div>
          </div>
        </template>
      </VirtualList>
      <div v-else class="empty">{{ filterActive ? t('msg.noMatch') : t('msg.empty') }}</div>
    </div>

    <MessageDetail v-model="detailVisible" :message="selected" />
  </div>
</template>

<style scoped>
.msglist {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  margin: 14px 0 10px;
}
.msg-head {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 2px 8px;
}
.title {
  font-weight: 600;
}
.filter-chip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  background: var(--primary-tint);
  color: var(--primary);
  border-radius: var(--radius-sm);
  padding: 3px 6px 3px 9px;
  max-width: 240px;
  font-family: var(--mono);
  font-size: 12px;
}
.filter-topic {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.chip-x {
  border: none;
  background: transparent;
  color: inherit;
  cursor: pointer;
  padding: 0 2px;
  font-size: 11px;
}
.f-topic,
.f-payload {
  width: 150px;
  flex-shrink: 0;
  font-size: 12px;
}
.f-topic {
  margin-left: auto;
}
.export-wrap {
  position: relative;
}
/* 时间范围筛选 */
.time-wrap {
  position: relative;
}
.time-active {
  color: var(--primary);
  border-color: var(--primary-border);
  background: var(--primary-tint);
}
.time-menu {
  position: absolute;
  right: 0;
  top: calc(100% + 4px);
  z-index: 10;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow);
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 280px;
}
.time-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--text-dim);
  white-space: nowrap;
}
.time-row .field-input {
  flex: 1;
  font-size: 12px;
}
.time-clear {
  align-self: flex-end;
}
.export-backdrop {
  position: fixed;
  inset: 0;
  z-index: 9;
}
.export-menu {
  position: absolute;
  right: 0;
  top: calc(100% + 4px);
  z-index: 10;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow);
  padding: 4px;
  display: flex;
  flex-direction: column;
  min-width: 150px;
}
.menu-item {
  border: none;
  background: transparent;
  text-align: left;
  padding: 6px 10px;
  font-size: 12px;
  color: var(--text);
  border-radius: var(--radius-sm);
  cursor: pointer;
  white-space: nowrap;
}
.menu-item:hover {
  background: var(--panel-2);
}
mark.hl,
/* v-html 注入的着色 payload 内嵌 mark 不带 scoped 属性，需 :deep 穿透 */
.b-payload :deep(mark.hl) {
  background: var(--highlight);
  color: inherit;
  border-radius: 2px;
  padding: 0 1px;
}
.msg-body {
  flex: 1;
  min-height: 0;
  position: relative;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-card);
  overflow: hidden;
}
.load-earlier {
  position: absolute;
  top: 8px;
  left: 50%;
  transform: translateX(-50%);
  z-index: 5;
  box-shadow: var(--shadow);
  border-radius: var(--radius-md);
}
.chat-item {
  height: 100%;
  display: flex;
  align-items: center;
  padding: 4px 16px;
}
.chat-item.in {
  justify-content: flex-start;
}
.chat-item.out {
  justify-content: flex-end;
}
.bubble {
  max-width: 76%;
  min-width: 0;
  border-radius: var(--radius-lg);
  padding: 7px 11px;
  cursor: pointer;
  border: 1px solid var(--border);
  overflow: hidden;
  transition: background 0.12s;
}
.chat-item.in .bubble {
  background: var(--panel-2);
  border-top-left-radius: 2px;
}
.chat-item.in .bubble:hover {
  background: color-mix(in srgb, var(--border) 45%, var(--panel-2));
}
.chat-item.out .bubble {
  background: var(--primary-tint);
  border-color: var(--primary-border);
  border-top-right-radius: 2px;
}
.chat-item.out .bubble:hover {
  background: var(--primary-tint-strong);
}
.bubble-head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 3px;
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex-shrink: 0;
}
.b-topic {
  font-family: var(--mono);
  font-size: 11px;
  font-weight: 600;
  color: var(--text-dim);
  word-break: break-all;
}
.b-dir {
  font-size: 10px;
  color: var(--text-faint);
}
.chat-item.in .b-dir {
  color: var(--primary);
}
.chat-item.out .b-dir {
  color: var(--warning);
}
.b-time {
  font-size: 10px;
  color: var(--text-faint);
  font-family: var(--mono);
  margin-left: auto;
  flex-shrink: 0;
}
.b-payload {
  font-family: var(--mono);
  font-size: 12px;
  line-height: 1.45;
  color: var(--text);
  word-break: break-all;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.retain {
  color: var(--warning);
}
.empty {
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--text-faint);
}
</style>
