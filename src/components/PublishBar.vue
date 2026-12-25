<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from '../i18n'
import { useConnStore } from '../stores/connections'
import DynamicValueMenu from './DynamicValueMenu.vue'
import JsonTextarea from './JsonTextarea.vue'
import TopicCombo from './TopicCombo.vue'

const { t } = useI18n()
const connStore = useConnStore()

const connected = () => connStore.activeStatus === 'connected'

// 动态值插入：菜单挂body层，插入文本写入 payload 编辑器光标处
const payloadTa = ref<InstanceType<typeof JsonTextarea> | null>(null)
const insertBtn = ref<HTMLButtonElement | null>(null)
const dvMenu = ref<InstanceType<typeof DynamicValueMenu> | null>(null)

function toggleInsertMenu() {
  dvMenu.value?.toggle(insertBtn.value)
}

// 切换连接：清空草稿并收起放大层
watch(
  () => connStore.activeId,
  () => connStore.resetDraft(),
)

// ---- payload 高度：顶缘把手拖拽调节，全局持久化 ----
const PUB_H_KEY = 'dragonfly.pubPayloadHeight'
const MIN_PAYLOAD_H = 72
const MIN_LIST_H = 160 // 消息列表至少保留的高度
/** 未拖拽过时的默认高度（原 textarea rows=4 的量级） */
const DEFAULT_PAYLOAD_H = 94
const payloadH = ref(Math.max(0, Number(localStorage.getItem(PUB_H_KEY)) || 0))

const pubEl = ref<HTMLElement | null>(null)

function clampH(h: number, max: number): number {
  return Math.min(max, Math.max(MIN_PAYLOAD_H, h))
}

/** 发布卡上缘把手：向上拖 payload 变高，消息列表相应变矮 */
function onHandleDown(e: MouseEvent) {
  if (!connected()) return
  e.preventDefault()
  const startY = e.clientY
  // JsonTextarea 根容器即滚动容器，高度以它为准
  const startH = payloadH.value || (pubEl.value?.querySelector('.json-ta') as HTMLElement | null)?.clientHeight || DEFAULT_PAYLOAD_H
  // 上限 = 当前高度 + 消息列表可让出的空间（previousElementSibling 即 .ws-body）
  const body = pubEl.value?.previousElementSibling as HTMLElement | null
  const maxH = startH + Math.max(0, (body?.clientHeight ?? 0) - MIN_LIST_H)
  const onMove = (ev: MouseEvent) => {
    payloadH.value = clampH(startH - (ev.clientY - startY), maxH)
  }
  const onUp = () => {
    localStorage.setItem(PUB_H_KEY, String(payloadH.value))
    document.removeEventListener('mousemove', onMove)
    document.removeEventListener('mouseup', onUp)
    document.body.style.userSelect = ''
  }
  document.body.style.userSelect = 'none'
  document.addEventListener('mousemove', onMove)
  document.addEventListener('mouseup', onUp)
}

async function send() {
  await connStore.sendDraft()
}
</script>

<template>
  <div ref="pubEl" class="pub card">
    <div class="pub-resizer" :class="{ disabled: !connected() }" title="" @mousedown="onHandleDown" />
    <div class="pub-row">
      <TopicCombo v-model="connStore.draft.topic" :disabled="!connected()" @enter="send" />
      <select v-model.number="connStore.draft.qos" class="field-select qos" :disabled="!connected()">
        <option :value="0">QoS 0</option>
        <option :value="1">QoS 1</option>
        <option :value="2">QoS 2</option>
      </select>
      <label class="retain" :class="{ disabled: !connected() }">
        <input v-model="connStore.draft.retain" type="checkbox" :disabled="!connected()" /> {{ t('pub.retain') }}
      </label>
      <button
        ref="insertBtn"
        class="btn btn-sm"
        :disabled="!connected()"
        :title="t('pub.insert')"
        @click="toggleInsertMenu"
      >
        {{ t('pub.insert') }} ▾
      </button>
      <button class="btn btn-sm" :disabled="!connected()" @click="connStore.formatDraftPayload()">
        {{ t('pub.format') }}
      </button>
      <button
        class="btn btn-primary"
        :disabled="!connected() || !connStore.draft.topic.trim()"
        @click="send"
      >
        {{ t('pub.send') }} ⇧
      </button>
    </div>
    <div class="payload-wrap">
      <JsonTextarea
        ref="payloadTa"
        v-model="connStore.draft.payload"
        class="payload"
        :style="{ height: (payloadH || DEFAULT_PAYLOAD_H) + 'px' }"
        :placeholder="t('pub.payloadPlaceholder')"
        :disabled="!connected()"
        @keydown.ctrl.enter.prevent="send"
        @keydown.meta.enter.prevent="send"
      />
      <DynamicValueMenu ref="dvMenu" @insert="(s: string) => payloadTa?.insertAtCursor(s)" />
      <button
        class="expand-btn"
        :title="t('pub.expand')"
        :disabled="!connected()"
        @click="connStore.openPubExpanded()"
      >
        ⛶
      </button>
    </div>
  </div>
</template>

<style scoped>
.pub {
  position: relative;
  flex-shrink: 0;
  /* 位于消息列内（MessageList 下方），与消息列表同宽 */
  margin: 0;
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}
/* 卡片上缘隐形把手：向上拖编辑区变高 */
.pub-resizer {
  position: absolute;
  top: -5px;
  left: 0;
  right: 0;
  height: 9px;
  cursor: row-resize;
  z-index: 10;
}
.pub-resizer:hover {
  background: color-mix(in srgb, var(--primary) 25%, transparent);
  border-radius: 4px;
}
.pub-resizer.disabled {
  cursor: not-allowed;
}
.pub-row {
  display: flex;
  gap: 8px;
  align-items: center;
}
.qos {
  width: 86px;
}
.retain {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  color: var(--text-dim);
  white-space: nowrap;
  cursor: pointer;
}
.retain.disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.payload-wrap {
  position: relative;
}
.payload {
  margin: 0;
}
.expand-btn {
  position: absolute;
  top: 5px;
  right: 8px;
  width: 22px;
  height: 22px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-faint);
  font-size: 13px;
  line-height: 1;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
}
.expand-btn:hover:not(:disabled) {
  background: var(--panel-2);
  color: var(--text);
}
.expand-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
</style>
