<script setup lang="ts">
withDefaults(defineProps<{ size?: number }>(), { size: 28 })

// 页面可能同时存在多个实例（侧栏 + hero），渐变 id 必须唯一
const gid = `globe-g-${Math.random().toString(36).slice(2, 8)}`
</script>

<template>
  <!-- 动态地球 logo：渐变球面 + 两条纬向点环反向旋转（纯 CSS 动画） -->
  <svg class="globe" :width="size" :height="size" viewBox="0 0 64 64" fill="none" aria-hidden="true">
    <defs>
      <linearGradient :id="gid" x1="10" y1="6" x2="54" y2="58" gradientUnits="userSpaceOnUse">
        <stop stop-color="var(--primary)" />
        <stop offset="1" stop-color="var(--primary-hover)" />
      </linearGradient>
    </defs>

    <!-- 球面与经纬网（静态，提供立体感） -->
    <circle cx="32" cy="32" r="26" :fill="`url(#${gid})`" />
    <ellipse cx="32" cy="32" rx="26" ry="10" stroke="rgba(255,255,255,0.28)" stroke-width="1.3" fill="none" />
    <ellipse cx="32" cy="32" rx="11" ry="26" stroke="rgba(255,255,255,0.18)" stroke-width="1.3" fill="none" />

    <!-- 纬向点环 A：赤道，正向旋转 -->
    <g class="squash squash-a">
      <g class="spin spin-a">
        <circle cx="56" cy="32" r="2.4" fill="#fff" opacity="0.95" />
        <circle cx="39.4" cy="54.8" r="1.8" fill="#fff" opacity="0.6" />
        <circle cx="12.6" cy="46.1" r="2" fill="#fff" opacity="0.8" />
        <circle cx="12.6" cy="17.9" r="1.6" fill="#fff" opacity="0.55" />
        <circle cx="39.4" cy="9.2" r="1.9" fill="#fff" opacity="0.7" />
      </g>
    </g>

    <!-- 纬向点环 B：南纬圈，反向旋转 -->
    <g class="squash squash-b">
      <g class="spin spin-b">
        <circle cx="45" cy="44" r="1.9" fill="#fff" opacity="0.85" />
        <circle cx="32" cy="57" r="1.5" fill="#fff" opacity="0.5" />
        <circle cx="19" cy="44" r="1.8" fill="#fff" opacity="0.7" />
        <circle cx="32" cy="31" r="1.4" fill="#fff" opacity="0.45" />
      </g>
    </g>

    <!-- 静态高光点 -->
    <circle cx="23" cy="20" r="3" fill="#fff" opacity="0.5" />
    <circle cx="40" cy="16" r="1.7" fill="#fff" opacity="0.35" />
  </svg>
</template>

<style scoped>
/* scale 把圆压成椭圆：点沿纬线椭圆轨道运动（绕纵轴旋转的投影） */
.squash {
  transform-box: view-box;
  transform-origin: 32px 32px;
}
.squash-a {
  transform: scale(1, 0.45);
}
.squash-b {
  transform-box: view-box;
  transform-origin: 32px 44px;
  transform: scale(1, 0.5);
}
.spin {
  transform-box: view-box;
  animation: globe-spin 6s linear infinite;
}
.spin-a {
  transform-origin: 32px 32px;
}
.spin-b {
  transform-origin: 32px 44px;
  animation: globe-spin-rev 9s linear infinite;
}
@keyframes globe-spin {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(360deg);
  }
}
@keyframes globe-spin-rev {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(-360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .spin-a,
  .spin-b {
    animation: none;
  }
}
</style>
