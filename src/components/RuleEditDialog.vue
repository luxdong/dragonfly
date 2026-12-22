<script setup lang="ts">
/**
 * 定时发送任务编辑弹窗（新建/编辑共用，居中 Dialog）。
 * - 调度四页签：定频 / 每日时刻 / 单次 / Cron；schedCfg 按页签组装 JSON
 * - 单次的 datetime-local 是分段编辑控件，不绑 :value（Vue 重渲染会强制回写打断
 *   分段编辑），打开/切换页签时命令式写入 DOM，与消息面板时间筛选同一处理
 * - 内容区复用 JsonTextarea + DynamicValueMenu：动态值占位符着色、插入光标处；
 *   发送前由 Rust 引擎按同一文法解析，历史不落发布历史
 */
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from '../i18n'
import { useAppStore } from '../stores/app'
import { useConnStore } from '../stores/connections'
import type { RuleInfo, ScheduleKind } from '../types'
import Dialog from './ui/Dialog.vue'
import DynamicValueMenu from './DynamicValueMenu.vue'
import JsonTextarea from './JsonTextarea.vue'

const props = defineProps<{ rule: RuleInfo | null }>()
const visible = defineModel<boolean>({ default: false })

const { t } = useI18n()
const appStore = useAppStore()
const connStore = useConnStore()

const name = ref('')
const enabled = ref(true)
const topic = ref('')
const qos = ref(0)
const retain = ref(false)
const schedKind = ref<ScheduleKind>('interval')
const payload = ref('')

// ---- 定频 ----
const every = ref(30)
const unit = ref<'s' | 'm' | 'h'>('s')
const maxRuns = ref<number | null>(null) // null = 不限
// ---- 每日时刻 ----
const times = ref<string[]>(['08:00:00'])
// ---- 单次（datetime-local 命令式管理） ----
const onceInput = ref<HTMLInputElement | null>(null)
const onceTs = ref(0)
// ---- Cron ----
const cronExpr = ref('0 0/5 * * * *')

const saving = ref(false)
const taRef = ref<InstanceType<typeof JsonTextarea> | null>(null)
const insertBtn = ref<HTMLButtonElement | null>(null)
const dvMenu = ref<InstanceType<typeof DynamicValueMenu> | null>(null)

const isEdit = computed(() => !!props.rule?.id)

function msToInput(ts: number): string {
  const d = new Date(ts)
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

function writeOnceInput() {
  if (onceInput.value) onceInput.value.value = onceTs.value ? msToInput(onceTs.value) : ''
}

function onOnceChange(e: Event) {
  const v = (e.target as HTMLInputElement).value
  if (!v) return // 分段编辑中间态，忽略
  const ms = new Date(v).getTime()
  if (!Number.isNaN(ms)) onceTs.value = ms
}

watch(visible, async (v) => {
  if (!v) return
  const r = props.rule
  if (r) {
    name.value = r.name
    enabled.value = r.enabled
    topic.value = r.topic
    qos.value = r.qos
    retain.value = r.retain
    schedKind.value = r.schedKind
    payload.value = r.payload
    try {
      const cfg = JSON.parse(r.schedCfg) as Record<string, unknown>
      if (r.schedKind === 'interval') {
        every.value = Number(cfg.every) || 30
        unit.value = (cfg.unit ?? 's') as 's' | 'm' | 'h'
        maxRuns.value = (cfg.maxRuns as number | undefined) ?? null
      } else if (r.schedKind === 'daily') {
        times.value = ((cfg.times as string[]) ?? []).slice()
        if (!times.value.length) times.value = ['08:00:00']
      } else if (r.schedKind === 'once') {
        onceTs.value = Number(cfg.at) || 0
      } else if (r.schedKind === 'cron') {
        cronExpr.value = String(cfg.expr ?? '')
      }
    } catch {
      // cfg 非法时保持页签默认
    }
  } else {
    name.value = ''
    enabled.value = true
    topic.value = ''
    qos.value = 0
    retain.value = false
    schedKind.value = 'interval'
    payload.value = ''
    every.value = 30
    unit.value = 's'
    maxRuns.value = null
    times.value = ['08:00:00']
    onceTs.value = 0
    cronExpr.value = '0 0/5 * * * *'
  }
  await nextTick()
  writeOnceInput()
})

watch(schedKind, async (k) => {
  if (k === 'once') {
    await nextTick()
    writeOnceInput()
  }
})

/** "08:00" → "08:00:00" */
function normalizeTime(s: string): string {
  const parts = s.split(':').map((x) => x.trim())
  while (parts.length < 3) parts.push('00')
  return parts.join(':')
}

function addTime() {
  if (times.value.length < 24) times.value.push('12:00:00')
}

function removeTime(i: number) {
  if (times.value.length > 1) times.value.splice(i, 1)
}

function buildCfg(): string {
  if (schedKind.value === 'interval') {
    const cfg: Record<string, unknown> = { every: Math.trunc(Number(every.value)) || 30, unit: unit.value }
    if (maxRuns.value !== null && maxRuns.value > 0) cfg.maxRuns = Math.trunc(maxRuns.value)
    return JSON.stringify(cfg)
  }
  if (schedKind.value === 'daily') {
    return JSON.stringify({ times: times.value.map(normalizeTime) })
  }
  if (schedKind.value === 'once') {
    return JSON.stringify({ at: onceTs.value })
  }
  return JSON.stringify({ expr: cronExpr.value.trim() })
}

function toggleInsertMenu() {
  dvMenu.value?.toggle(insertBtn.value)
}

async function save() {
  const cid = connStore.activeId
  if (!cid || saving.value) return
  if (!name.value.trim()) {
    appStore.toast(t('rule.nameRequired'), 'error')
    return
  }
  if (!topic.value.trim()) {
    appStore.toast(t('rule.topicRequired'), 'error')
    return
  }
  if (schedKind.value === 'once' && !onceTs.value) {
    appStore.toast(t('rule.onceRequired'), 'error')
    return
  }
  saving.value = true
  const ok = await connStore.saveRule({
    id: props.rule?.id,
    connectionId: cid,
    name: name.value.trim(),
    topic: topic.value.trim(),
    payload: payload.value,
    qos: qos.value,
    retain: retain.value,
    schedKind: schedKind.value,
    schedCfg: buildCfg(),
    enabled: enabled.value,
  })
  saving.value = false
  if (ok) {
    visible.value = false
    appStore.toast(t('rule.saved'), 'success')
  }
}

async function remove() {
  const r = props.rule
  const cid = connStore.activeId
  if (!r || !cid) return
  if (!confirm(t('rule.deleteConfirm'))) return
  const ok = await connStore.deleteRule(r.id, cid)
  if (ok) {
    visible.value = false
    appStore.toast(t('rule.deleted'), 'success')
  }
}

function toggleEnabled() {
  enabled.value = !enabled.value
}
</script>

<template>
  <Dialog v-model="visible" :title="isEdit ? t('rule.editTitle') : t('rule.newTitle')" :width="640">
    <div class="re-body">
      <div class="re-row">
        <span class="re-label">{{ t('rule.name') }}</span>
        <input v-model="name" class="field-input re-grow text" maxlength="50" />
        <span class="re-label">{{ t('rule.enabled') }}</span>
        <span class="sw" :class="{ on: enabled }" @click="toggleEnabled" />
      </div>
      <div class="re-row">
        <span class="re-label">{{ t('rule.topic') }}</span>
        <input v-model="topic" class="field-input re-grow mono" :placeholder="t('rule.topicPlaceholder')" />
        <select v-model.number="qos" class="field-select re-qos">
          <option :value="0">QoS 0</option>
          <option :value="1">QoS 1</option>
          <option :value="2">QoS 2</option>
        </select>
        <label class="re-retain"><input v-model="retain" type="checkbox" /> {{ t('pub.retain') }}</label>
      </div>
      <div class="re-row" style="align-items: flex-start">
        <span class="re-label" style="margin-top: 5px">{{ t('rule.schedule') }}</span>
        <div class="re-grow" style="display: flex; flex-direction: column; gap: 8px">
          <div class="seg">
            <span :class="{ on: schedKind === 'interval' }" @click="schedKind = 'interval'">{{ t('rule.tabInterval') }}</span>
            <span :class="{ on: schedKind === 'daily' }" @click="schedKind = 'daily'">{{ t('rule.tabDaily') }}</span>
            <span :class="{ on: schedKind === 'once' }" @click="schedKind = 'once'">{{ t('rule.tabOnce') }}</span>
            <span :class="{ on: schedKind === 'cron' }" @click="schedKind = 'cron'">Cron</span>
          </div>

          <!-- 定频 -->
          <div v-if="schedKind === 'interval'" class="re-sub">
            <span class="re-dim">{{ t('rule.every') }}</span>
            <input v-model.number="every" type="number" min="1" class="field-input re-num" />
            <div class="seg">
              <span :class="{ on: unit === 's' }" @click="unit = 's'">{{ t('rule.unitS') }}</span>
              <span :class="{ on: unit === 'm' }" @click="unit = 'm'">{{ t('rule.unitM') }}</span>
              <span :class="{ on: unit === 'h' }" @click="unit = 'h'">{{ t('rule.unitH') }}</span>
            </div>
            <span class="re-dim">{{ t('rule.maxRuns') }}</span>
            <input
              :value="maxRuns ?? ''"
              type="number"
              min="1"
              class="field-input re-num"
              :placeholder="t('rule.unlimited')"
              @change="maxRuns = Number(($event.target as HTMLInputElement).value) || null"
            />
          </div>

          <!-- 每日时刻 -->
          <div v-else-if="schedKind === 'daily'" class="re-sub" style="flex-direction: column; align-items: stretch">
            <div v-for="(tm, i) in times" :key="i" class="re-sub" style="margin-bottom: 4px">
              <input
                :value="tm"
                type="time"
                step="1"
                class="field-input"
                @change="times[i] = ($event.target as HTMLInputElement).value || tm"
              />
              <button class="btn btn-sm re-del" :disabled="times.length <= 1" @click="removeTime(i)">✕</button>
            </div>
            <button class="btn btn-sm re-add" :disabled="times.length >= 24" @click="addTime">＋ {{ t('rule.addTime') }}</button>
          </div>

          <!-- 单次 -->
          <div v-else-if="schedKind === 'once'" class="re-sub">
            <input ref="onceInput" type="datetime-local" step="1" class="field-input" @change="onOnceChange" />
            <span class="re-dim">{{ t('rule.onceHint') }}</span>
          </div>

          <!-- Cron -->
          <div v-else class="re-sub" style="flex-direction: column; align-items: stretch; gap: 4px">
            <input v-model="cronExpr" class="field-input mono" placeholder="0 0/5 * * * *" />
            <span class="re-hint">{{ t('rule.cronHint') }}</span>
          </div>
        </div>
      </div>
      <div class="re-row" style="align-items: flex-start">
        <span class="re-label" style="margin-top: 5px">{{ t('rule.content') }}</span>
        <div class="re-grow" style="display: flex; flex-direction: column; gap: 4px">
          <div style="position: relative">
            <JsonTextarea
              ref="taRef"
              v-model="payload"
              class="re-payload"
              :placeholder="t('rule.payloadPlaceholder')"
            />
            <button
              ref="insertBtn"
              class="btn btn-sm re-insert"
              :title="t('pub.insert')"
              @click="toggleInsertMenu"
            >
              {{ t('pub.insert') }} ▾
            </button>
          </div>
          <DynamicValueMenu ref="dvMenu" @insert="(s: string) => taRef?.insertAtCursor(s)" />
          <span class="re-hint">{{ t('rule.payloadHint') }}</span>
        </div>
      </div>
    </div>
    <template #footer>
      <button v-if="isEdit" class="btn btn-danger" @click="remove">{{ t('common.delete') }}</button>
      <button class="btn" @click="visible = false">{{ t('common.cancel') }}</button>
      <button class="btn btn-primary" :disabled="saving" @click="save">{{ t('common.save') }}</button>
    </template>
  </Dialog>
</template>

<style scoped>
.re-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.re-row {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 12px;
}
.re-label {
  width: 64px;
  color: var(--text-dim);
  flex-shrink: 0;
}
.re-grow {
  flex: 1;
  min-width: 0;
}
.re-qos {
  width: 84px;
  flex-shrink: 0;
}
.re-retain {
  display: flex;
  align-items: center;
  gap: 4px;
  color: var(--text-dim);
  white-space: nowrap;
  cursor: pointer;
  flex-shrink: 0;
}
.seg {
  display: inline-flex;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  overflow: hidden;
}
.seg span {
  padding: 4px 14px;
  font-size: 12px;
  color: var(--text-dim);
  cursor: pointer;
  transition: background 0.12s, color 0.12s;
}
.seg span:hover {
  background: var(--panel-2);
}
.seg span.on {
  background: var(--primary);
  color: #fff;
}
.re-sub {
  display: flex;
  align-items: center;
  gap: 8px;
}
.re-dim {
  color: var(--text-dim);
  white-space: nowrap;
}
.re-num {
  width: 72px;
}
.re-del {
  color: var(--danger);
}
.re-add {
  align-self: flex-start;
}
.re-hint {
  font-size: 11px;
  color: var(--text-faint);
}
.re-payload {
  height: 110px;
}
.re-insert {
  position: absolute;
  top: 5px;
  right: 8px;
}
/* 行内开关（与订阅面板/抽屉同款） */
.sw {
  width: 26px;
  height: 15px;
  border-radius: 8px;
  background: var(--border);
  position: relative;
  flex-shrink: 0;
  cursor: pointer;
  transition: background 0.15s;
}
.sw::after {
  content: '';
  position: absolute;
  top: 2px;
  left: 2px;
  width: 11px;
  height: 11px;
  border-radius: 50%;
  background: #fff;
  transition: left 0.15s;
}
.sw.on {
  background: var(--primary);
}
.sw.on::after {
  left: auto;
  right: 2px;
}
</style>
