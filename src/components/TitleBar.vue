<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { api, updateEvents } from '../api'
import { useI18n } from '../i18n'
import { useAppStore } from '../stores/app'
import { useConnStore } from '../stores/connections'
import type { DownloadProgress } from '../types'

const { t } = useI18n()
const appStore = useAppStore()
const connStore = useConnStore()
const router = useRouter()
const win = getCurrentWindow()

const bubbleVisible = ref(false)
const checking = ref(false)
const error = ref('')
const downloading = ref(false)
const installing = ref(false)
const progress = ref<DownloadProgress>({ received: 0, total: 0 })
const downloadedPath = ref('')
const wrapRef = ref<HTMLElement | null>(null)

const percent = computed(() =>
  progress.value.total > 0
    ? Math.min(100, Math.round((progress.value.received / progress.value.total) * 100))
    : 0,
)

function parseVersion(v: string): number[] {
  return v
    .trim()
    .replace(/^[vV]/, '')
    .split('.')
    .map((p) => Number.parseInt(p, 10) || 0)
}

/** 分段数值比较：1.2.10 > 1.2.9 */
function isNewer(latest: string, current: string): boolean {
  const l = parseVersion(latest)
  const c = parseVersion(current)
  for (let i = 0; i < Math.max(l.length, c.length); i++) {
    const li = l[i] ?? 0
    const ci = c[i] ?? 0
    if (li !== ci) return li > ci
  }
  return false
}

const currentVersion = computed(() => appStore.currentVersion || appStore.updateInfo?.currentVersion || '')
/** 只有确实比当前版本新时，才允许展示下载入口 */
const hasUpdate = computed(() => {
  const latest = appStore.updateInfo?.latestVersion
  return !!latest && !!currentVersion.value && isNewer(latest, currentVersion.value)
})

function fmtSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return (bytes / 1024 / 1024).toFixed(1) + ' MB'
  if (bytes >= 1024) return (bytes / 1024).toFixed(0) + ' KB'
  return bytes + ' B'
}

let closeTimer: number | null = null

/** 点击云朵：打开气泡并检查（已有更新卡片/下载中时不重复检查） */
async function onCloud(e: MouseEvent) {
  e.stopPropagation()
  if (closeTimer) {
    clearTimeout(closeTimer)
    closeTimer = null
  }
  bubbleVisible.value = true
  if (checking.value || downloading.value || appStore.updateInfo) return
  checking.value = true
  error.value = ''
  try {
    const info = await api.checkUpdate()
    appStore.updateInfo = info
    if (info) appStore.currentVersion = info.currentVersion
    if (!info) {
      // 无更新时自动收起
      closeTimer = window.setTimeout(() => (bubbleVisible.value = false), 4000)
    }
  } catch (err) {
    error.value = String(err)
    closeTimer = window.setTimeout(() => (bubbleVisible.value = false), 8000)
  } finally {
    checking.value = false
  }
}

/** 点外部关闭 */
function onDocClick() {
  if (bubbleVisible.value) bubbleVisible.value = false
}
onMounted(() => document.addEventListener('click', onDocClick))
onUnmounted(() => {
  document.removeEventListener('click', onDocClick)
  if (closeTimer) clearTimeout(closeTimer)
})

const unlisten = updateEvents.onProgress((p) => (progress.value = p))
onUnmounted(() => unlisten.then((fn) => fn()))

async function download() {
  if (!hasUpdate.value || !appStore.updateInfo) return
  downloading.value = true
  progress.value = { received: 0, total: appStore.updateInfo.assetSize }
  try {
    downloadedPath.value = await api.downloadUpdate(appStore.updateInfo)
    appStore.toast(t('update.downloadDone'), 'success')
    // 下载完成后直接进入安装，无需再点一次“立即安装”
    await install()
  } catch (e) {
    appStore.toast(`${t('update.downloadFailed')}: ${e}`, 'error')
  } finally {
    downloading.value = false
  }
}

async function install() {
  if (!downloadedPath.value) return
  installing.value = true
  try {
    await api.installUpdate(downloadedPath.value)
  } catch (e) {
    installing.value = false
    downloadedPath.value = ''
    appStore.toast(`${t('update.installFailed')}: ${e}`, 'error')
  }
}

const minimize = () => win.minimize()
const toggleMaximize = () => win.toggleMaximize()
const close = () => win.close()

/** 当前连接运行中的定时任务数（抽屉入口红点） */
const runningRules = computed(() => {
  const id = connStore.activeId
  const arr = id ? connStore.rules[id] ?? [] : []
  return arr.filter((r) => r.enabled).length
})
</script>

<template>
  <div class="titlebar">
    <!-- 品牌标识只在侧栏展示，标题栏仅保留拖拽区与窗口控制 -->
    <div class="tb-drag" data-tauri-drag-region />

    <!-- 定时发送抽屉入口 -->
    <button
      class="tb-btn tb-clock"
      :class="{ active: appStore.timerDrawerOpen }"
      :title="t('timer.title')"
      @click.stop="appStore.toggleTimerDrawer()"
    >
      <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <circle cx="12" cy="12" r="9" />
        <path d="M12 7v5l3 2" />
      </svg>
      <span v-if="runningRules > 0" class="tb-dot run-dot" />
    </button>

    <!-- 设置入口 -->
    <button class="tb-btn" :title="t('sidebar.settings')" @click="router.push('/settings')">
      <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <circle cx="12" cy="12" r="3" />
        <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
      </svg>
    </button>

    <!-- 更新中心入口 -->
    <div ref="wrapRef" class="tb-cloud-wrap">
      <button
        class="tb-btn tb-cloud"
        :class="{ 'has-update': hasUpdate }"
        :title="currentVersion ? `${t('update.title')} · v${currentVersion}` : t('update.title')"
        @click.stop="onCloud"
      >
        <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z" />
        </svg>
        <span v-if="hasUpdate" class="tb-dot" />
      </button>

      <!-- 更新气泡 -->
      <div v-if="bubbleVisible" class="tb-bubble" @click.stop>
        <!-- 当前版本 / 新版本对比：无论是否已是最新都展示 -->
        <div class="uc-versions">
          <span class="uc-version-label">{{ t('update.current') }}</span>
          <span class="uc-version">{{ currentVersion ? `v${currentVersion}` : '…' }}</span>
          <template v-if="hasUpdate">
            <span class="uc-arrow">→</span>
            <span class="uc-version-label">{{ t('update.newVersion') }}</span>
            <span class="uc-version new">v{{ appStore.updateInfo?.latestVersion }}</span>
            <span class="uc-size">{{ fmtSize(appStore.updateInfo?.assetSize ?? 0) }}</span>
          </template>
        </div>

        <div v-if="checking" class="tb-bubble-text">{{ t('update.checking') }}</div>

        <div v-else-if="error" class="tb-bubble-text error">{{ error }}</div>

        <template v-else-if="hasUpdate">
          <pre v-if="appStore.updateInfo?.notes" class="uc-notes">{{ appStore.updateInfo.notes }}</pre>

          <div v-if="downloading || downloadedPath" class="uc-progress">
            <div class="uc-bar">
              <div class="uc-bar-fill" :style="{ width: (downloadedPath ? 100 : percent) + '%' }" />
            </div>
            <span class="uc-pct">
              {{
                installing
                  ? t('update.installing')
                  : downloadedPath
                    ? t('update.downloadDone')
                    : `${t('update.downloading')} ${percent}%`
              }}
            </span>
          </div>

          <div v-if="!downloadedPath" class="uc-actions">
            <button class="btn btn-primary btn-sm" :disabled="downloading" @click="download">
              {{ downloading ? t('update.downloading') : t('update.download') }}
            </button>
          </div>
        </template>

        <div v-else class="tb-bubble-text">{{ t('update.upToDate') }}</div>
      </div>
    </div>

    <!-- 窗口控制 -->
    <button class="tb-btn" title="—" @click="minimize">
      <svg viewBox="0 0 12 12" width="12" height="12"><path d="M1 6h10" stroke="currentColor" stroke-width="1.2" /></svg>
    </button>
    <button class="tb-btn" title="□" @click="toggleMaximize">
      <svg viewBox="0 0 12 12" width="12" height="12"><rect x="1.5" y="1.5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1.2" /></svg>
    </button>
    <button class="tb-btn tb-close" title="✕" @click="close">
      <svg viewBox="0 0 12 12" width="12" height="12"><path d="M1 1l10 10M11 1L1 11" stroke="currentColor" stroke-width="1.2" /></svg>
    </button>
  </div>
</template>

<style scoped>
.titlebar {
  height: 36px;
  flex-shrink: 0;
  display: flex;
  align-items: stretch;
  justify-content: flex-end;
  background: var(--panel);
  border-bottom: 1px solid var(--border);
  user-select: none;
}
.tb-drag {
  flex: 1;
}
.tb-cloud-wrap {
  position: relative;
  display: flex;
  align-items: stretch;
}
.tb-btn {
  width: 44px;
  border: none;
  background: transparent;
  color: var(--text-dim);
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  position: relative;
  transition: background 0.12s, color 0.12s;
}
.tb-btn:hover {
  background: var(--panel-2);
  color: var(--text);
}
.tb-cloud.has-update {
  color: var(--primary);
}
.tb-clock.active {
  color: var(--primary);
}
.tb-dot {
  position: absolute;
  top: 7px;
  right: 9px;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--danger);
  border: 1px solid var(--panel);
}
/* 定时任务运行中绿点 */
.tb-dot.run-dot {
  background: var(--success);
}
.tb-bubble {
  position: absolute;
  top: calc(100% + 6px);
  right: 4px;
  z-index: 1200;
  width: 340px;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow);
  padding: 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  align-items: stretch;
}
.tb-bubble-text {
  font-size: 12px;
  color: var(--text-dim);
}
.tb-bubble-text.error {
  color: var(--danger);
}
.uc-versions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.uc-version-label {
  font-size: 11px;
  color: var(--text-faint);
}
.uc-version {
  font-family: var(--mono);
  font-weight: 700;
  font-size: 13px;
  color: var(--text);
}
.uc-version.new {
  font-size: 14px;
  color: var(--primary);
}
.uc-arrow {
  margin: 0 2px;
  font-size: 12px;
  color: var(--text-faint);
}
.uc-size {
  margin-left: auto;
  font-size: 11px;
  color: var(--text-faint);
  font-family: var(--mono);
}
.uc-notes {
  margin: 0;
  font-size: 11px;
  line-height: 1.5;
  color: var(--text-dim);
  white-space: pre-wrap;
  word-break: break-word;
  max-height: 110px;
  overflow-y: auto;
  background: var(--panel-2);
  border-radius: var(--radius-sm);
  padding: 6px 8px;
}
.uc-progress {
  margin-top: 2px;
}
.uc-bar {
  height: 5px;
  border-radius: 3px;
  background: var(--panel-2);
  overflow: hidden;
}
.uc-bar-fill {
  height: 100%;
  background: var(--primary);
  transition: width 0.2s;
}
.uc-pct {
  display: block;
  margin-top: 3px;
  font-size: 10px;
  color: var(--text-dim);
  font-family: var(--mono);
}
.uc-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}
.tb-close:hover {
  background: var(--danger);
  color: #fff;
}
</style>
