<script setup lang="ts">
/**
 * 定时发送抽屉（P3 形态，见 design/timer-panel-preview.html）：
 * 标题栏时钟入口 → 右缘滑出 300px，遮罩点击关闭。展示当前连接的任务卡片
 * （状态点/名称/开关、调度摘要→topic、下次倒计时、上次结果、✎ 编辑），
 * 倒计时每秒本地刷新；数据来自 connections store（切连接/打开时刷新）。
 */
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from '../i18n'
import { useAppStore } from '../stores/app'
import { useConnStore } from '../stores/connections'
import type { RuleInfo } from '../types'
import RuleEditDialog from './RuleEditDialog.vue'

const { t } = useI18n()
const appStore = useAppStore()
const connStore = useConnStore()

const editVisible = ref(false)
const editing = ref<RuleInfo | null>(null)

const rules = computed<RuleInfo[]>(() => (connStore.activeId ? connStore.rules[connStore.activeId] ?? [] : []))
const runningCount = computed(() => rules.value.filter((r) => r.enabled).length)

/** 每秒刷新倒计时（抽屉开着才有意义，但定时器常驻代价可忽略） */
const now = ref(Date.now())
const tick = window.setInterval(() => (now.value = Date.now()), 1000)
onUnmounted(() => window.clearInterval(tick))

watch(
  () => appStore.timerDrawerOpen,
  (open) => {
    if (open && connStore.activeId) void connStore.loadRules(connStore.activeId)
  },
)

function fmtCountdown(target: number): string {
  const diff = target - now.value
  if (diff <= 0) return t('timer.due')
  const s = Math.floor(diff / 1000)
  if (s < 60) return `${s}s`
  const m = Math.floor(s / 60)
  if (m < 60) return `${m}m${String(s % 60).padStart(2, '0')}s`
  const h = Math.floor(m / 60)
  return `${h}h${String(m % 60).padStart(2, '0')}m`
}

function fmtTime(ts: number): string {
  return new Date(ts).toLocaleTimeString('zh-CN', { hour12: false })
}

function fmtDateTime(ts: number): string {
  const d = new Date(ts)
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

/** 上次结果摘要 */
function lastResult(r: RuleInfo): { cls: string; text: string } {
  if (!r.lastStatus) return { cls: 'dim', text: t('timer.notFired') }
  if (r.lastStatus === 'ok') {
    const base = '✓ ' + fmtTime(r.lastRunTs ?? 0)
    return { cls: 'ok', text: r.lastDetail ? `${base} · ${t('timer.maxReached')}` : base }
  }
  if (r.lastStatus === 'skipped') {
    return {
      cls: 'warn',
      text: '⚠ ' + (r.lastDetail === 'connection offline' ? t('timer.offlineSkip') : r.lastDetail ?? ''),
    }
  }
  return { cls: 'err', text: '✗ ' + (r.lastDetail || 'error') }
}

/** 调度摘要（卡片第二行） */
function schedSummary(r: RuleInfo): string {
  try {
    const cfg = JSON.parse(r.schedCfg) as Record<string, unknown>
    if (r.schedKind === 'interval') {
      const unit = t('timer.unit.' + (cfg.unit ?? 's'))
      return t('timer.schedEvery', { n: String(cfg.every ?? ''), unit })
    }
    if (r.schedKind === 'daily') {
      return t('timer.schedDaily', { times: ((cfg.times as string[]) ?? []).join(' / ') })
    }
    if (r.schedKind === 'once') return fmtDateTime(Number(cfg.at ?? 0))
    if (r.schedKind === 'cron') return 'cron: ' + String(cfg.expr ?? '')
  } catch {
    // cfg 非法时回退原文
  }
  return r.schedCfg
}

function openNew() {
  editing.value = null
  editVisible.value = true
}

function openEdit(r: RuleInfo) {
  editing.value = r
  editVisible.value = true
}

async function onToggle(r: RuleInfo) {
  if (!connStore.activeId) return
  await connStore.toggleRule(r.id, connStore.activeId, !r.enabled)
}
</script>

<template>
  <Teleport to="body">
    <div v-if="appStore.timerDrawerOpen" class="td-overlay" @click="appStore.toggleTimerDrawer()" />
    <div v-if="appStore.timerDrawerOpen" class="td-drawer">
      <div class="td-head">
        <span class="td-title">⏱ {{ t('timer.title') }}</span>
        <span class="badge">{{ runningCount }} / {{ rules.length }}</span>
        <button
          class="btn btn-primary btn-sm td-new"
          :disabled="!connStore.activeId"
          :title="t('timer.new')"
          @click="openNew"
        >
          ＋ {{ t('timer.new') }}
        </button>
        <button class="td-close" :title="t('common.close')" @click="appStore.toggleTimerDrawer()">✕</button>
      </div>
      <div class="td-body">
        <template v-if="rules.length">
          <div v-for="r in rules" :key="r.id" class="td-card card" @click="openEdit(r)">
            <div class="td-r1">
              <span class="dot" :class="r.enabled && r.nextFireTs !== null ? 'run' : 'pause'" />
              <span class="td-name" :title="r.name">{{ r.name }}</span>
              <span class="sw" :class="{ on: r.enabled }" @click.stop="onToggle(r)" />
            </div>
            <div class="td-r2" :title="`${schedSummary(r)} → ${r.topic}`">
              {{ schedSummary(r) }} <span class="td-arrow">→</span> {{ r.topic }}
            </div>
            <div class="td-r3">
              <span class="td-next">
                {{
                  r.enabled
                    ? r.nextFireTs !== null
                      ? t('timer.next') + ' ' + fmtCountdown(r.nextFireTs)
                      : t('timer.off')
                    : t('timer.paused')
                }}
              </span>
              <span class="td-last" :class="lastResult(r).cls" :title="lastResult(r).text">{{ lastResult(r).text }}</span>
              <span class="td-edit">✎</span>
            </div>
          </div>
        </template>
        <div v-else class="td-empty">
          <p>{{ t('timer.empty') }}</p>
          <p class="td-hint">{{ connStore.activeId ? t('timer.emptyHint') : t('timer.noConn') }}</p>
        </div>
      </div>
    </div>
    <RuleEditDialog v-model="editVisible" :rule="editing" />
  </Teleport>
</template>

<style scoped>
.td-overlay {
  position: fixed;
  inset: 0;
  z-index: 1400;
  background: rgba(0, 0, 0, 0.3);
}
.td-drawer {
  position: fixed;
  top: 36px; /* 标题栏高度，抽屉从其下方滑出 */
  right: 0;
  bottom: 0;
  width: 300px;
  z-index: 1401;
  background: var(--bg);
  border-left: 1px solid var(--border);
  box-shadow: var(--shadow);
  display: flex;
  flex-direction: column;
  animation: td-in 0.22s ease;
}
@keyframes td-in {
  from {
    transform: translateX(100%);
  }
}
.td-head {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 10px 12px 8px;
  flex-shrink: 0;
}
.td-title {
  font-size: 12px;
  font-weight: 600;
}
.td-new {
  margin-left: auto;
}
.td-close {
  width: 26px;
  height: 26px;
  border: none;
  background: transparent;
  color: var(--text-faint);
  border-radius: var(--radius-sm);
  cursor: pointer;
  font-size: 12px;
}
.td-close:hover {
  background: var(--panel-2);
  color: var(--text);
}
.td-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 0 8px 10px;
}
.td-card {
  padding: 9px 10px;
  margin: 2px 0 8px;
  cursor: pointer;
  transition: background 0.12s;
}
.td-card:hover {
  background: var(--panel-2);
}
.td-r1 {
  display: flex;
  align-items: center;
  gap: 7px;
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex-shrink: 0;
}
.dot.run {
  background: var(--success);
}
.dot.pause {
  background: var(--idle);
}
.td-name {
  font-size: 12px;
  font-weight: 600;
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/* 行内开关（与订阅面板同款） */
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
.td-r2 {
  font-family: var(--mono);
  font-size: 10.5px;
  color: var(--text-dim);
  margin-top: 4px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.td-arrow {
  color: var(--text-faint);
}
.td-r3 {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 5px;
  font-size: 10.5px;
  font-family: var(--mono);
}
.td-next {
  color: var(--text-dim);
  flex-shrink: 0;
}
.td-last {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.td-last.ok {
  color: var(--success);
}
.td-last.warn {
  color: var(--warning);
}
.td-last.err {
  color: var(--danger);
}
.td-last.dim {
  color: var(--text-faint);
}
.td-edit {
  color: var(--text-faint);
  flex-shrink: 0;
}
.td-empty {
  text-align: center;
  color: var(--text-faint);
  font-size: 12px;
  padding: 36px 12px;
}
.td-hint {
  margin-top: 6px;
  font-size: 11px;
}
</style>
