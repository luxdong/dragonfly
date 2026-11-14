<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from '../i18n'
import { useConnStore } from '../stores/connections'
import type { PublishRecord } from '../types'

const props = defineProps<{ disabled?: boolean }>()
/** 仅 topic 文本；payload/QoS/Retain 由调用方持有，本组件不触碰 */
const model = defineModel<string>({ default: '' })
const emit = defineEmits<{ enter: [] }>()

const { t } = useI18n()
const connStore = useConnStore()

const open = ref(false)
const rootRef = ref<HTMLElement | null>(null)
const panelStyle = ref<Record<string, string>>({})
/** 打开时锚点（输入框）的矩形，用于区分"锚点真移动"与"无关区域内部滚动" */
const lastRect = ref<DOMRect | null>(null)

interface TopicEntry {
  topic: string
  ts: number
  pinned: boolean
}

/** 当前连接发布历史去重：收藏靠前，其余按最近发布时间倒序 */
const entries = computed<TopicEntry[]>(() => {
  const id = connStore.activeId
  const list: PublishRecord[] = id ? connStore.publishHistory[id] ?? [] : []
  const byTopic = new Map<string, TopicEntry>()
  for (const r of list) {
    const cur = byTopic.get(r.topic)
    if (cur) {
      if (r.ts > cur.ts) cur.ts = r.ts
      if (r.pinned) cur.pinned = true
    } else {
      byTopic.set(r.topic, { topic: r.topic, ts: r.ts, pinned: r.pinned })
    }
  }
  return [...byTopic.values()].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
    return b.ts - a.ts
  })
})

const filtered = computed(() => {
  const q = model.value.trim().toLowerCase()
  if (!q) return entries.value
  return entries.value.filter((e) => e.topic.toLowerCase().includes(q))
})

function fmtTime(ts: number) {
  return new Date(ts).toLocaleTimeString('zh-CN', { hour12: false })
}

/** fixed 定位面板：默认向下展开，底部空间不足时向上翻（发布栏贴近窗口底缘） */
function positionPanel(r: DOMRect) {
  const H = 240
  const below = window.innerHeight - r.bottom
  const above = r.top
  if (below > H + 12 || below > above) {
    panelStyle.value = {
      left: `${r.left}px`,
      top: `${r.bottom + 4}px`,
      minWidth: `${Math.max(r.width, 260)}px`,
      maxHeight: `${Math.min(H, below - 8)}px`,
    }
  } else {
    panelStyle.value = {
      left: `${r.left}px`,
      bottom: `${window.innerHeight - r.top + 4}px`,
      minWidth: `${Math.max(r.width, 260)}px`,
      maxHeight: `${Math.min(H, above - 8)}px`,
    }
  }
}

function show() {
  if (props.disabled) return
  const r = rootRef.value?.getBoundingClientRect()
  if (!r) return
  lastRect.value = r
  positionPanel(r)
  open.value = true
}

function toggle() {
  if (open.value) close()
  else show()
}

function close() {
  open.value = false
}

function pick(e: TopicEntry) {
  // 共识：仅回填主题，payload 内容不要修改
  model.value = e.topic
  close()
}

function onDocMousedown(e: MouseEvent) {
  if (!open.value) return
  const target = e.target as Element | null
  if (rootRef.value?.contains(e.target as Node)) return
  if (target?.closest?.('.tc-panel')) return
  close()
}

function onEsc(e: KeyboardEvent) {
  if (e.key === 'Escape' && open.value) {
    e.stopPropagation()
    close()
  }
}

/** 滚动/缩放时只有锚点真的移动才重定位；消息列表等无关区域内部滚动不影响下拉（修复误关闭） */
function onScrollOrResize() {
  if (!open.value) return
  const r = rootRef.value?.getBoundingClientRect()
  if (!r) {
    close()
    return
  }
  const base = lastRect.value
  if (
    base &&
    (Math.abs(base.left - r.left) > 0.5 ||
      Math.abs(base.top - r.top) > 0.5 ||
      Math.abs(base.width - r.width) > 0.5)
  ) {
    lastRect.value = r
    positionPanel(r)
  }
}

// 切换连接后历史列表已换代，直接收起
watch(
  () => connStore.activeId,
  () => {
    if (open.value) close()
  },
)

function bindListeners(bind: boolean) {
  if (bind) {
    document.addEventListener('mousedown', onDocMousedown, true)
    window.addEventListener('keydown', onEsc, true)
    window.addEventListener('scroll', onScrollOrResize, true)
    window.addEventListener('resize', onScrollOrResize)
  } else {
    document.removeEventListener('mousedown', onDocMousedown, true)
    window.removeEventListener('keydown', onEsc, true)
    window.removeEventListener('scroll', onScrollOrResize, true)
    window.removeEventListener('resize', onScrollOrResize)
  }
}

watch(open, (v) => bindListeners(v))
onUnmounted(() => bindListeners(false))
</script>

<template>
  <div ref="rootRef" class="topic-combo">
    <input
      v-model="model"
      class="field-input tc-input"
      :disabled="disabled"
      :placeholder="t('pub.topicPlaceholder')"
      @keydown.enter="emit('enter')"
    />
    <button
      class="tc-btn"
      :class="{ active: open }"
      :title="t('pub.pickTopic')"
      :disabled="disabled"
      @click="toggle"
    >
      ▾
    </button>

    <Teleport to="body">
      <div v-if="open" class="tc-panel" :style="panelStyle">
        <template v-if="filtered.length">
          <button v-for="e in filtered" :key="e.topic" class="tc-item" @click="pick(e)">
            <span v-if="e.pinned" class="tc-star" title="★">⭐</span>
            <span class="tc-topic" :title="e.topic">{{ e.topic }}</span>
            <span class="tc-time">{{ fmtTime(e.ts) }}</span>
          </button>
        </template>
        <div v-else class="tc-empty">{{ t('ph.empty') }}</div>
      </div>
    </Teleport>
  </div>
</template>

<style scoped>
.topic-combo {
  flex: 1;
  min-width: 0;
  position: relative;
  display: flex;
}
.tc-input {
  flex: 1;
  min-width: 0;
  font-family: var(--mono);
  padding-right: 30px;
}
.tc-btn {
  position: absolute;
  right: 4px;
  top: 50%;
  transform: translateY(-50%);
  width: 22px;
  height: 22px;
  border: none;
  background: transparent;
  color: var(--text-faint);
  border-radius: var(--radius-sm);
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  transition: background 0.12s, color 0.12s;
}
.tc-btn:hover:not(:disabled),
.tc-btn.active {
  background: var(--panel-2);
  color: var(--text);
}
.tc-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
.tc-panel {
  position: fixed;
  z-index: 1300;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow);
  overflow-y: auto;
  padding: 4px;
  max-width: 440px;
}
.tc-item {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  border: none;
  background: transparent;
  padding: 6px 8px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  text-align: left;
  font-size: var(--fs-md);
  color: var(--text);
}
.tc-item:hover {
  background: var(--panel-2);
}
.tc-star {
  font-size: 11px;
  flex-shrink: 0;
}
.tc-topic {
  flex: 1;
  min-width: 0;
  font-family: var(--mono);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tc-time {
  flex-shrink: 0;
  font-size: var(--fs-xs);
  color: var(--text-faint);
  font-family: var(--mono);
}
.tc-empty {
  text-align: center;
  color: var(--text-faint);
  font-size: var(--fs-md);
  padding: 16px 8px;
}
</style>
