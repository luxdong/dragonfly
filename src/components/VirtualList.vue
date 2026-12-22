<script setup lang="ts" generic="T">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'

/**
 * 动态高度虚拟滚动：行高由内容自然撑开（ResizeObserver 逐行实测），
 * 未实测的行用 itemHeight 估算兜底（同时是行 minHeight）；前缀和数组 +
 * 二分查找定位可视区，仍然只渲染可视窗口内的行，绝不一次性渲染全量数组。
 * - 视口上方的行高变化按偏移差补偿 scrollTop，内容视觉位置不跳；
 * - prepend 场景用 captureAnchor(key) 锚定原首行，加载完成后按新旧偏移差回滚视口；
 * - 内容整体换代（如消息气泡格式化开关切换）用 clearHeights() 清空实测缓存，
 *   行先回落到估算 minHeight，再被重新实测收敛，避免旧缓存把新矮内容钉在高行上。
 */
const props = withDefaults(
  defineProps<{
    items: T[]
    /** 未实测行的估算高度（行的 minHeight 兜底） */
    itemHeight: number
    itemKey: (item: T, index: number) => string | number
    autoScroll?: boolean
    buffer?: number
  }>(),
  { autoScroll: true, buffer: 8 },
)

const emit = defineEmits<{ (e: 'top', value: boolean): void }>()

const container = ref<HTMLElement | null>(null)
const scrollTop = ref(0)
const viewHeight = ref(0)
let stickBottom = true

onMounted(() => {
  viewHeight.value = container.value?.clientHeight ?? 0
  window.addEventListener('resize', onWinResize)
  ro = new ResizeObserver(onMeasure)
})

function onWinResize() {
  viewHeight.value = container.value?.clientHeight ?? 0
}

// ---------------------------------------------------------------- 行高实测

/** 版本号：heightCache 变化时自增，驱动 offsets/模板 minHeight 重算 */
const heightsVersion = ref(0)
/** key → 实测行高（不淘汰：同一消息内容不变，高度稳定） */
const heightCache = new Map<string | number, number>()
const elByKey = new Map<string | number, Element>()
const keyByEl = new Map<Element, string | number>()
let ro: ResizeObserver | null = null
/** 本批测量中视口上方行高变化的累计补偿量 */
let pendingCompensation = 0

function setRowRef(key: string | number) {
  return (el: unknown) => {
    const e = el as Element | null
    if (e) {
      elByKey.set(key, e)
      keyByEl.set(e, key)
      ro?.observe(e)
    } else {
      const old = elByKey.get(key)
      if (old) {
        ro?.unobserve(old)
        keyByEl.delete(old)
        elByKey.delete(key)
      }
    }
  }
}

function onMeasure(entries: ResizeObserverEntry[]) {
  let changed = false
  for (const en of entries) {
    const key = keyByEl.get(en.target)
    if (key === undefined) continue
    const h = Math.max(1, Math.round((en.target as HTMLElement).offsetHeight))
    const prev = heightCache.get(key)
    if (prev === h) continue
    if (prev !== undefined) {
      // 用 bump 前的 offsets 判断该行是否在视口上方，是则累计补偿
      const idx = keyIndex(key)
      if (idx >= 0 && offsets.value[idx] < scrollTop.value) pendingCompensation += h - prev
    }
    heightCache.set(key, h)
    changed = true
  }
  if (!changed) return
  const el = container.value
  if (el && pendingCompensation !== 0) {
    el.scrollTop += pendingCompensation
    scrollTop.value = el.scrollTop
    pendingCompensation = 0
  }
  heightsVersion.value++
}

function keyIndex(key: string | number): number {
  for (let i = 0; i < props.items.length; i++) {
    if (props.itemKey(props.items[i], i) === key) return i
  }
  return -1
}

/** 行的 minHeight：实测值优先，未实测用估算（模板调用会追踪 heightsVersion） */
function rowMinHeight(key: string | number): number {
  void heightsVersion.value
  return heightCache.get(key) ?? props.itemHeight
}

/** 内容整体换代（同 key 行的内容形态变化）时清空实测缓存，交由重新实测收敛 */
function clearHeights() {
  heightCache.clear()
  heightsVersion.value++
}

// ---------------------------------------------------------------- 可视区计算

const offsets = computed(() => {
  void heightsVersion.value
  const n = props.items.length
  const arr = new Array<number>(n + 1)
  arr[0] = 0
  for (let i = 0; i < n; i++) {
    arr[i + 1] = arr[i] + (heightCache.get(props.itemKey(props.items[i], i)) ?? props.itemHeight)
  }
  return arr
})

const totalHeight = computed(() => offsets.value[offsets.value.length - 1])

/** 二分查找：最后一个上缘 ≤ scrollTop 的行下标 */
function findStart(top: number): number {
  const arr = offsets.value
  let lo = 0
  let hi = props.items.length - 1
  let ans = 0
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    if (arr[mid] <= top) {
      ans = mid
      lo = mid + 1
    } else {
      hi = mid - 1
    }
  }
  return ans
}

const renderStart = computed(() => Math.max(0, findStart(scrollTop.value) - props.buffer))
const padTop = computed(() => offsets.value[renderStart.value] ?? 0)

const end = computed(() => {
  void heightsVersion.value
  const arr = offsets.value
  let i = renderStart.value
  const bottom = scrollTop.value + viewHeight.value
  while (i < props.items.length && arr[i] < bottom) i++
  return Math.min(props.items.length, i + props.buffer * 2)
})

const visible = computed(() => props.items.slice(renderStart.value, end.value))

// ---------------------------------------------------------------- 滚动行为

function onScroll() {
  const el = container.value
  if (!el) return
  scrollTop.value = el.scrollTop
  stickBottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 64
  emit('top', el.scrollTop <= 2)
}

function scrollToBottom() {
  nextTick(() => {
    const el = container.value
    if (el) {
      el.scrollTop = el.scrollHeight
      stickBottom = true
    }
  })
}

// ---- prepend 锚定：MessageList 加载更早前 captureAnchor(原首行 key)，
//      items 换代后按该行新旧偏移差回滚 scrollTop，动态行高下保持视口位置 ----
let pendingAnchorKey: string | number | null = null
let pendingAnchorOffset = 0

function captureAnchor(key: string | number) {
  const idx = keyIndex(key)
  if (idx === -1) return
  pendingAnchorKey = key
  pendingAnchorOffset = offsets.value[idx]
}

watch(
  () => props.items,
  async () => {
    if (pendingAnchorKey === null) return
    const key = pendingAnchorKey
    await nextTick()
    if (pendingAnchorKey !== key) return
    pendingAnchorKey = null
    const idx = keyIndex(key)
    const el = container.value
    if (idx >= 0 && el) {
      el.scrollTop += offsets.value[idx] - pendingAnchorOffset
      scrollTop.value = el.scrollTop
    }
  },
)

watch(
  () => props.items.length,
  async (n, old) => {
    if (n > (old ?? 0) && pendingAnchorKey === null && props.autoScroll && stickBottom) {
      await nextTick()
      const el = container.value
      if (el) el.scrollTop = el.scrollHeight
    }
  },
)

onUnmounted(() => {
  window.removeEventListener('resize', onWinResize)
  ro?.disconnect()
  ro = null
  elByKey.clear()
  keyByEl.clear()
})

defineExpose({ scrollToBottom, captureAnchor, clearHeights })
</script>

<template>
  <div ref="container" class="virtual-list" @scroll.passive="onScroll">
    <div class="virtual-phantom" :style="{ height: totalHeight + 'px' }">
      <div class="virtual-window" :style="{ transform: `translateY(${padTop}px)` }">
        <div
          v-for="(item, i) in visible"
          :key="itemKey(item, renderStart + i)"
          :ref="setRowRef(itemKey(item, renderStart + i))"
          :style="{ minHeight: rowMinHeight(itemKey(item, renderStart + i)) + 'px' }"
        >
          <slot name="item" :item="item" :index="renderStart + i" />
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.virtual-list {
  height: 100%;
  overflow-y: auto;
  overflow-x: hidden;
}
.virtual-phantom {
  position: relative;
}
.virtual-window {
  position: absolute;
  left: 0;
  right: 0;
  top: 0;
  will-change: transform;
}
</style>
