<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'

withDefaults(defineProps<{ size?: number }>(), { size: 28 })

// —— 透明点阵球：fibonacci 布点 + 真 3D 双轴旋转逐帧投影（参考实现参数，按 28~128px 显示尺寸适配）——
const SPHERE_R = 27
const POINT_COUNT = 140
const VEL_Y = 0.015 // 绕 Y 轴角速度（rad/帧，照参考）
const VEL_X = 0.008 // 绕 X 轴角速度
/** 点径与透明度随深度连续渐变；下限抬高过参考比例（0.27~0.76），否则 28px 侧栏下点小于半像素 */
const R_MIN = 0.85
const R_SPAN = 1.35

interface Vec3 {
  x: number
  y: number
  z: number
}
interface Proj {
  x: number
  y: number
  z: number
  r: number
  o: number
}

/** fibonacci 球面均匀布点（只生成一次，多实例共享） */
const BASE: Vec3[] = (() => {
  const pts: Vec3[] = []
  const GA = Math.PI * (3 - Math.sqrt(5))
  for (let i = 0; i < POINT_COUNT; i++) {
    const y = 1 - (i / (POINT_COUNT - 1)) * 2
    const r = Math.sqrt(Math.max(0, 1 - y * y))
    const phi = i * GA
    pts.push({ x: Math.cos(phi) * r, y, z: Math.sin(phi) * r })
  }
  return pts
})()

let ay = 0.6
let ax = -0.35
let raf = 0

const dots = ref<Proj[]>([])

function project(p: Vec3): Proj {
  const x1 = p.x * Math.cos(ay) - p.z * Math.sin(ay)
  const z1 = p.x * Math.sin(ay) + p.z * Math.cos(ay)
  const y1 = p.y * Math.cos(ax) - z1 * Math.sin(ax)
  const z2 = p.y * Math.sin(ax) + z1 * Math.cos(ax)
  const s = (z2 + 1) / 2 // 归一深度：0=背面 → 1=正面
  return {
    x: 32 + x1 * SPHERE_R,
    y: 32 - y1 * SPHERE_R, // 画布 y 向下
    z: z2,
    r: R_MIN + s * R_SPAN,
    o: 0.25 + s * 0.75,
  }
}

function renderFrame() {
  ay += VEL_Y
  ax += VEL_X
  // 背（z 小）先画，正面点盖在上层
  dots.value = BASE.map(project).sort((a, b) => a.z - b.z)
}

function tick() {
  renderFrame()
  raf = requestAnimationFrame(tick)
}

onMounted(() => {
  renderFrame()
  if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches) tick()
})
onUnmounted(() => cancelAnimationFrame(raf))
</script>

<template>
  <!-- 透明点阵球（无底徽），点色跟随主题 token：浅色主题墨黑点 / 深色主题浅白点 -->
  <svg class="globe" :width="size" :height="size" viewBox="0 0 64 64" fill="none" aria-hidden="true">
    <g class="dots">
      <circle v-for="(d, i) in dots" :key="i" :cx="d.x.toFixed(2)" :cy="d.y.toFixed(2)" :r="d.r.toFixed(2)" :opacity="d.o.toFixed(2)" />
    </g>
  </svg>
</template>

<style scoped>
.dots {
  fill: var(--text);
}
</style>
