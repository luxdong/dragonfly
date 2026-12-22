<script setup lang="ts">
/**
 * 动态值插入面板：锚定在触发按钮下方弹出（空间不足自动上翻），分区列出
 * 环境变量 / 数值 / 字符串 / 日期时间占位符，点击后 emit insert 由调用方
 * 写入编辑器光标处。定位与关闭逻辑沿用 TopicCombo 的方案：
 * Teleport to body + fixed 定位 + 捕获阶段 document mousedown/Esc 关闭 +
 * scroll/resize 时锚点矩形比对重定位（无关区域内部滚动不误关）。
 */
import { onUnmounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { makePlaceholder } from '../dynValues'
import { useI18n } from '../i18n'
import { useAppStore } from '../stores/app'

const emit = defineEmits<{ insert: [text: string] }>()

const { t } = useI18n()
const appStore = useAppStore()
const router = useRouter()

const open = ref(false)
const anchorEl = ref<HTMLElement | null>(null)
const panelStyle = ref<Record<string, string>>({})
/** 打开时锚点的矩形，用于区分"锚点真移动"与"无关区域内部滚动" */
const lastRect = ref<DOMRect | null>(null)

// 面板内参数（关闭重开保留上次输入）
const numMin = ref(0)
const numMax = ref(100)
const strLen = ref(8)

/** fixed 定位面板：默认向下展开，底部空间不足时向上翻（发布栏贴近窗口底缘） */
function positionPanel(r: DOMRect) {
  const H = 430
  const W = 320
  const below = window.innerHeight - r.bottom
  const above = r.top
  if (below > H + 12 || below > above) {
    panelStyle.value = {
      left: `${Math.min(r.left, window.innerWidth - W - 8)}px`,
      top: `${r.bottom + 4}px`,
      width: `${W}px`,
      maxHeight: `${Math.min(H, below - 8)}px`,
    }
  } else {
    panelStyle.value = {
      left: `${Math.min(r.left, window.innerWidth - W - 8)}px`,
      bottom: `${window.innerHeight - r.top + 4}px`,
      width: `${W}px`,
      maxHeight: `${Math.min(H, above - 8)}px`,
    }
  }
}

function show(el: HTMLElement) {
  anchorEl.value = el
  lastRect.value = el.getBoundingClientRect()
  positionPanel(lastRect.value)
  open.value = true
}

/** 点击触发按钮切换；el 为触发按钮元素（外部 mousedown 关闭时排除它） */
function toggle(el: HTMLElement | null) {
  if (open.value || !el) close()
  else show(el)
}

function close() {
  open.value = false
}

function insert(text: string) {
  emit('insert', text)
  close()
}

function insertEnv(key: string) {
  insert(makePlaceholder('env', key))
}

function insertNumber() {
  const lo = Math.trunc(Number(numMin.value)) || 0
  const hi = Math.trunc(Number(numMax.value)) || 0
  insert(makePlaceholder('number', `${lo}-${hi}`))
}

function insertString() {
  const len = Math.trunc(Number(strLen.value)) || 8
  insert(makePlaceholder('string', String(Math.min(1024, Math.max(1, len)))))
}

function goSettings() {
  close()
  router.push('/settings')
}

function onDocMousedown(e: MouseEvent) {
  if (!open.value) return
  const target = e.target as Element | null
  if (anchorEl.value?.contains(e.target as Node)) return
  if (target?.closest?.('.dv-panel')) return
  close()
}

function onEsc(e: KeyboardEvent) {
  if (e.key === 'Escape' && open.value) {
    e.stopPropagation()
    close()
  }
}

/** 滚动/缩放时只有锚点真的移动才重定位；无关区域内部滚动不影响面板 */
function onScrollOrResize() {
  if (!open.value) return
  const el = anchorEl.value
  const r = el?.getBoundingClientRect()
  if (!el || !r) {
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

defineExpose({ toggle })
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="dv-panel" :style="panelStyle">
      <div class="dv-scroll">
        <!-- 环境变量 -->
        <div class="dv-section">
          <div class="dv-sec-title">{{ t('dyn.envTitle') }}</div>
          <template v-if="appStore.envVars.length">
            <button v-for="v in appStore.envVars" :key="v.id" class="dv-item" @click="insertEnv(v.key)">
              <span class="dv-label" :title="`${v.key}=${v.value}`">{{ v.key }}</span>
              <span class="dv-ph">{{ '${env.' + v.key + '}' }}</span>
            </button>
          </template>
          <div v-else class="dv-empty">{{ t('dyn.envEmpty') }}</div>
          <button class="dv-manage" @click="goSettings">{{ t('dyn.envManage') }} →</button>
        </div>

        <!-- 数值 -->
        <div class="dv-section">
          <div class="dv-sec-title">{{ t('dyn.numTitle') }}</div>
          <div class="dv-row">
            <input v-model.number="numMin" type="number" class="field-input dv-num" :placeholder="t('dyn.min')" />
            <span class="dv-dash">–</span>
            <input v-model.number="numMax" type="number" class="field-input dv-num" :placeholder="t('dyn.max')" />
            <button class="btn btn-sm" @click="insertNumber">{{ t('dyn.randInt') }}</button>
          </div>
          <button class="dv-item" @click="insert(makePlaceholder('seq'))">
            <span class="dv-label">{{ t('dyn.seq') }}</span>
            <span class="dv-ph">${seq}</span>
          </button>
        </div>

        <!-- 字符串 -->
        <div class="dv-section">
          <div class="dv-sec-title">{{ t('dyn.strTitle') }}</div>
          <div class="dv-row">
            <input v-model.number="strLen" type="number" class="field-input dv-num" :placeholder="t('dyn.len')" />
            <button class="btn btn-sm" @click="insertString">{{ t('dyn.randStr') }}</button>
          </div>
          <button class="dv-item" @click="insert(makePlaceholder('uuid'))">
            <span class="dv-label">{{ t('dyn.uuid') }}</span>
            <span class="dv-ph">${uuid}</span>
          </button>
        </div>

        <!-- 日期时间 -->
        <div class="dv-section">
          <div class="dv-sec-title">{{ t('dyn.dateTitle') }}</div>
          <button class="dv-item" @click="insert(makePlaceholder('date'))">
            <span class="dv-label">{{ t('dyn.date') }}</span>
            <span class="dv-ph">${date}</span>
          </button>
          <button class="dv-item" @click="insert(makePlaceholder('time'))">
            <span class="dv-label">{{ t('dyn.time') }}</span>
            <span class="dv-ph">${time}</span>
          </button>
          <button class="dv-item" @click="insert(makePlaceholder('datetime'))">
            <span class="dv-label">{{ t('dyn.datetime') }}</span>
            <span class="dv-ph">${datetime}</span>
          </button>
          <button class="dv-item" @click="insert(makePlaceholder('tsms'))">
            <span class="dv-label">{{ t('dyn.tsMs') }}</span>
            <span class="dv-ph">${timestamp:ms}</span>
          </button>
          <button class="dv-item" @click="insert(makePlaceholder('tss'))">
            <span class="dv-label">{{ t('dyn.tsS') }}</span>
            <span class="dv-ph">${timestamp:s}</span>
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.dv-panel {
  position: fixed;
  z-index: 1300;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.dv-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 4px;
}
.dv-section {
  padding-bottom: 6px;
  margin-bottom: 6px;
  border-bottom: 1px solid var(--border);
}
.dv-section:last-child {
  border-bottom: none;
  margin-bottom: 0;
  padding-bottom: 0;
}
.dv-sec-title {
  font-size: var(--fs-xs);
  font-weight: 600;
  color: var(--primary);
  padding: 5px 6px 3px;
}
.dv-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  border: none;
  background: transparent;
  padding: 5px 8px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  text-align: left;
  font-size: var(--fs-md);
  color: var(--text);
}
.dv-item:hover {
  background: var(--panel-2);
}
.dv-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.dv-ph {
  flex-shrink: 0;
  font-family: var(--mono);
  font-size: var(--fs-xs);
  color: var(--json-var);
}
.dv-empty {
  color: var(--text-faint);
  font-size: var(--fs-sm);
  padding: 4px 8px 6px;
}
.dv-manage {
  display: block;
  width: 100%;
  border: none;
  background: transparent;
  color: var(--primary);
  font-size: var(--fs-sm);
  padding: 5px 8px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  text-align: left;
}
.dv-manage:hover {
  background: var(--panel-2);
}
.dv-row {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 3px 6px;
}
.dv-num {
  width: 76px;
  font-size: var(--fs-md);
  padding: 4px 6px;
}
.dv-dash {
  color: var(--text-faint);
}
</style>
