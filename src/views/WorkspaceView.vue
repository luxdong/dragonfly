<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { IDLE_COLOR, STATUS_COLORS } from '../colors'
import { useI18n } from '../i18n'
import { useAppStore } from '../stores/app'
import { useConnStore } from '../stores/connections'
import Dialog from '../components/ui/Dialog.vue'
import DragonflyLogo from '../components/DragonflyLogo.vue'
import DynamicValueMenu from '../components/DynamicValueMenu.vue'
import JsonTextarea from '../components/JsonTextarea.vue'
import MessageList from '../components/MessageList.vue'
import TopicCombo from '../components/TopicCombo.vue'
import PublishBar from '../components/PublishBar.vue'
import PublishHistoryPanel from '../components/PublishHistoryPanel.vue'
import SubscriptionsPanel from '../components/SubscriptionsPanel.vue'

const route = useRoute()
const { t } = useI18n()
const appStore = useAppStore()
const connStore = useConnStore()

watch(
  () => route.params.id,
  (id) => {
    connStore.select(typeof id === 'string' && id ? id : null)
  },
  { immediate: true },
)

// ---- 左栏宽度（订阅 + 发布记录共用），持久化 ----
const WIDTH_KEY = 'dragonfly.subsWidth'
const MIN_W = 220
const MAX_W = 560
const leftWidth = ref(clampWidth(Number(localStorage.getItem(WIDTH_KEY)) || 280))

// ---- 左栏内订阅块高度（发布记录占剩余），持久化 ----
const HEIGHT_KEY = 'dragonfly.subsHeight'
const leftCol = ref<HTMLElement | null>(null)
const subsHeight = ref(clampHeight(Number(localStorage.getItem(HEIGHT_KEY)) || 260))

function clampWidth(w: number): number {
  return Math.min(MAX_W, Math.max(MIN_W, w))
}

function clampHeight(h: number): number {
  const max = Math.max(120, (leftCol.value?.clientHeight ?? 600) - 120)
  return Math.min(max, Math.max(100, h))
}

/** 左栏右缘：调宽 */
function onColResizeStart(e: MouseEvent) {
  e.preventDefault()
  const startX = e.clientX
  const startW = leftWidth.value
  const onMove = (ev: MouseEvent) => {
    leftWidth.value = clampWidth(startW + (ev.clientX - startX))
  }
  const onUp = () => {
    localStorage.setItem(WIDTH_KEY, String(leftWidth.value))
    document.removeEventListener('mousemove', onMove)
    document.removeEventListener('mouseup', onUp)
    document.body.style.userSelect = ''
  }
  document.body.style.userSelect = 'none'
  document.addEventListener('mousemove', onMove)
  document.addEventListener('mouseup', onUp)
}

/** 两块之间：调订阅块高度（发布记录占剩余） */
function onRowResizeStart(e: MouseEvent) {
  e.preventDefault()
  const startY = e.clientY
  const startH = subsHeight.value
  const onMove = (ev: MouseEvent) => {
    subsHeight.value = clampHeight(startH + (ev.clientY - startY))
  }
  const onUp = () => {
    localStorage.setItem(HEIGHT_KEY, String(subsHeight.value))
    document.removeEventListener('mousemove', onMove)
    document.removeEventListener('mouseup', onUp)
    document.body.style.userSelect = ''
  }
  document.body.style.userSelect = 'none'
  document.addEventListener('mousemove', onMove)
  document.addEventListener('mouseup', onUp)
}

const profile = computed(() => connStore.activeProfile)
const status = computed(() => connStore.activeStatus)
const connected = computed(() => status.value === 'connected')

// ---- 放大编辑弹窗：Esc 关闭，打开时聚焦 payload，发送成功自动关闭 ----
const ovText = ref<InstanceType<typeof JsonTextarea> | null>(null)
const dlgInsertBtn = ref<HTMLButtonElement | null>(null)
const dlgDvMenu = ref<InstanceType<typeof DynamicValueMenu> | null>(null)

function toggleDlgInsertMenu() {
  dlgDvMenu.value?.toggle(dlgInsertBtn.value)
}

function onDialogKey(e: KeyboardEvent) {
  if (e.key === 'Escape' && connStore.pubExpanded) connStore.closePubExpanded()
}

watch(
  () => connStore.pubExpanded,
  async (open) => {
    if (open) {
      await nextTick()
      ovText.value?.focus()
      window.addEventListener('keydown', onDialogKey)
    } else {
      window.removeEventListener('keydown', onDialogKey)
    }
  },
)
onUnmounted(() => window.removeEventListener('keydown', onDialogKey))

async function sendFromDialog() {
  const ok = await connStore.sendDraft()
  if (ok) {
    connStore.closePubExpanded()
    appStore.toast(t('pub.sent'), 'success')
  }
}
const statusText = computed(() => t(`status.${status.value}`))
const statusColor = computed(() => STATUS_COLORS[status.value] ?? IDLE_COLOR)

function toggleConnect() {
  if (!profile.value) return
  if (status.value === 'connected' || status.value === 'connecting' || status.value === 'reconnecting') {
    connStore.disconnect(profile.value.id)
  } else {
    connStore.connect(profile.value.id)
  }
}
</script>

<template>
  <div class="workspace">
    <template v-if="connStore.profiles.length === 0">
      <div class="hero">
        <DragonflyLogo :size="256" />
        <h1>{{ t('workspace.empty.title') }}</h1>
        <p>{{ t('workspace.empty.desc') }}</p>
        <button class="btn btn-primary" @click="appStore.openConnForm(null)">＋ {{ t('sidebar.new') }}</button>
        <p class="hint">{{ t('workspace.empty.hint') }}</p>
      </div>
    </template>

    <div v-else-if="!profile" class="hero">
      <DragonflyLogo :size="256" />
      <h1>{{ t('workspace.empty.title') }}</h1>
      <p>{{ t('workspace.empty.hint') }}</p>
    </div>

    <template v-else-if="profile">
      <div class="ws-head">
        <span
          class="status-dot big"
          :style="{ background: statusColor, boxShadow: `0 0 0 3px ${statusColor}2e` }"
        />
        <span class="ws-name">{{ profile.name }}</span>
        <span class="badge mono">{{ profile.protocol }}://{{ profile.host }}:{{ profile.port }}</span>
        <span class="badge">MQTT {{ profile.protocolVersion === 5 ? '5.0' : '3.1.1' }}</span>
        <span class="status-text" :style="{ color: statusColor }">{{ statusText }}</span>
        <span v-if="status === 'error' && connStore.statusErrors[profile.id]" class="err" :title="connStore.statusErrors[profile.id]">
          {{ connStore.statusErrors[profile.id] }}
        </span>
        <div class="spacer" />
        <button class="btn btn-sm" @click="appStore.openConnForm(profile)">{{ t('common.edit') }}</button>
        <button
          class="btn btn-sm"
          :class="status === 'connected' ? 'btn-danger' : 'btn-primary'"
          :disabled="status === 'connecting'"
          @click="toggleConnect"
        >
          {{ status === 'connected' || status === 'reconnecting' ? t('conn.disconnect') : t('conn.connect') }}
        </button>
      </div>

      <div class="ws-body">
        <div ref="leftCol" class="left-col" :style="{ width: leftWidth + 'px', '--subs-h': subsHeight + 'px' }">
          <SubscriptionsPanel />
          <div class="row-resizer" @mousedown="onRowResizeStart" />
          <PublishHistoryPanel />
          <div class="left-resizer" @mousedown="onColResizeStart" />
        </div>
        <div class="msg-area">
          <MessageList />
          <PublishBar />
        </div>
      </div>

      <!-- 放大编辑弹窗：与底部发布栏共享同一份草稿 -->
      <Dialog v-model="connStore.pubExpanded" :title="t('pub.title')" :width="760">
        <div class="pub-dlg">
          <div class="pub-dlg-row">
            <TopicCombo v-model="connStore.draft.topic" :disabled="!connected" />
            <select v-model.number="connStore.draft.qos" class="field-select dlg-qos" :disabled="!connected">
              <option :value="0">QoS 0</option>
              <option :value="1">QoS 1</option>
              <option :value="2">QoS 2</option>
            </select>
            <label class="dlg-retain" :class="{ disabled: !connected }">
              <input v-model="connStore.draft.retain" type="checkbox" :disabled="!connected" />
              {{ t('pub.retain') }}
            </label>
          </div>
          <JsonTextarea
            ref="ovText"
            v-model="connStore.draft.payload"
            class="dlg-payload"
            :placeholder="t('pub.payloadPlaceholder')"
            :disabled="!connected"
            @keydown.ctrl.enter.prevent="sendFromDialog"
            @keydown.meta.enter.prevent="sendFromDialog"
          />
          <DynamicValueMenu ref="dlgDvMenu" @insert="(s: string) => ovText?.insertAtCursor(s)" />
        </div>
        <template #footer>
          <span class="dlg-hint">Ctrl+Enter {{ t('pub.send') }}</span>
          <button class="btn" @click="connStore.closePubExpanded()">{{ t('common.cancel') }}</button>
          <button
            ref="dlgInsertBtn"
            class="btn"
            :disabled="!connected"
            :title="t('pub.insert')"
            @click="toggleDlgInsertMenu"
          >
            {{ t('pub.insert') }} ▾
          </button>
          <button class="btn" :disabled="!connected" @click="connStore.formatDraftPayload()">
            {{ t('pub.format') }}
          </button>
          <button
            class="btn btn-primary"
            :disabled="!connected || !connStore.draft.topic.trim()"
            @click="sendFromDialog"
          >
            {{ t('pub.send') }} ⇧
          </button>
        </template>
      </Dialog>
    </template>
  </div>
</template>

<style scoped>
.workspace {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.hero {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 16px;
}
.hero h1 {
  font-size: 20px;
}
.hero p {
  color: var(--text-dim);
}
.hero .hint {
  font-size: 12px;
  color: var(--text-faint);
}
.ws-head {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 16px;
  border-bottom: 1px solid var(--border);
  background: var(--panel);
}
.status-dot.big {
  width: 11px;
  height: 11px;
}
.ws-name {
  font-size: 15px;
  font-weight: 700;
}
.mono {
  font-family: var(--mono);
}
.status-text {
  font-size: 12px;
  font-weight: 600;
}
.err {
  font-size: 11px;
  color: var(--danger);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 280px;
}
.spacer {
  flex: 1;
}
.ws-body {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 0;
  /* 底部/右侧留白：左栏与消息列（含发布栏）贯通到底并保持页边距 */
  padding: 0 14px 14px;
}
.left-col {
  flex-shrink: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  position: relative;
  margin-right: 14px;
  overflow: hidden;
}
.row-resizer {
  flex-shrink: 0;
  height: 8px;
  margin: -2px 0;
  cursor: row-resize;
  z-index: 10;
}
.row-resizer:hover {
  background: color-mix(in srgb, var(--primary) 25%, transparent);
}
.left-resizer {
  position: absolute;
  top: 0;
  right: -6px;
  width: 8px;
  height: 100%;
  cursor: col-resize;
  z-index: 10;
}
.left-resizer:hover {
  background: color-mix(in srgb, var(--primary) 25%, transparent);
}
.msg-area {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
}
/* 放大编辑弹窗内容 */
.pub-dlg {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.pub-dlg-row {
  display: flex;
  align-items: center;
  gap: 8px;
}
.dlg-qos {
  width: 86px;
  flex-shrink: 0;
}
.dlg-retain {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: var(--fs-md);
  color: var(--text-dim);
  white-space: nowrap;
  cursor: pointer;
}
.dlg-retain.disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.dlg-payload {
  height: min(46vh, 430px);
}
.dlg-hint {
  margin-right: auto;
  font-size: var(--fs-md);
  color: var(--text-faint);
  font-family: var(--mono);
}
</style>
