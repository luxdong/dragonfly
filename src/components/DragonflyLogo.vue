<script setup lang="ts">
withDefaults(defineProps<{ size?: number }>(), { size: 28 })
</script>

<template>
  <!-- 实色蜻蜓标（俯视飞行姿态，形制参照 design/logo/dragonfly-ref.html）：大复眼、
       分节细长腹、后掠前后翅（前翅长后掠少、后翅短后掠多）带翅痣、收拢的足。
       机身右倾 18° 爬升；翅色=品牌晴空蓝（前后两档），身色跟随主题 --text；
       ≥64px 时加悬停浮动。足与腹节等细节在 28px 侧栏尺寸下自然隐没，256px 欢迎页可见。 -->
  <svg class="dfly" :class="{ bob: size >= 64 }" :width="size" :height="size" viewBox="0 0 100 100" fill="none" aria-hidden="true">
    <g transform="translate(46,52) rotate(18) scale(0.95) translate(-50,-50)">
      <g class="wings">
        <!-- 后翅：短、后掠 26° -->
        <g transform="rotate(26 53.5 41.5)">
          <path
            class="hind"
            d="M53.5 41.5 C59.5 38.7 66.5 37.9 73.5 38.4 C80.5 38.9 87.5 40.2 93.3 42.4 C90 45.2 83 46.6 75.5 46.2 C66 45.6 57.5 43.6 53.5 43.1 Z"
          />
          <path class="stag" d="M80.2 39.1 L84.8 40 L84.6 41.5 L80 40.5 Z" />
        </g>
        <g transform="translate(106 0) scale(-1 1)">
          <g transform="rotate(26 53.5 41.5)">
            <path
              class="hind"
              d="M53.5 41.5 C59.5 38.7 66.5 37.9 73.5 38.4 C80.5 38.9 87.5 40.2 93.3 42.4 C90 45.2 83 46.6 75.5 46.2 C66 45.6 57.5 43.6 53.5 43.1 Z"
            />
            <path class="stag" d="M80.2 39.1 L84.8 40 L84.6 41.5 L80 40.5 Z" />
          </g>
        </g>
        <!-- 前翅：长、后掠 14° -->
        <g transform="rotate(14 53.5 32.5)">
          <path
            class="front"
            d="M53.5 32.5 C60 29.5 70 28.8 78 29.3 C85 29.8 92 31.5 97.3 33.8 C94 36.6 87 38.2 79 37.6 C69 36.8 59 35.4 53.5 34 Z"
          />
          <path class="stag" d="M84.6 30.4 L89.4 31.6 L89 33 L84.2 31.7 Z" />
        </g>
        <g transform="translate(106 0) scale(-1 1)">
          <g transform="rotate(14 53.5 32.5)">
            <path
              class="front"
              d="M53.5 32.5 C60 29.5 70 28.8 78 29.3 C85 29.8 92 31.5 97.3 33.8 C94 36.6 87 38.2 79 37.6 C69 36.8 59 35.4 53.5 34 Z"
            />
            <path class="stag" d="M84.6 30.4 L89.4 31.6 L89 33 L84.2 31.7 Z" />
          </g>
        </g>
      </g>

      <!-- 收拢的足（飞行中前伸，低透明度：小尺寸隐没、欢迎页点缀） -->
      <g class="limbs">
        <path d="M53 30.5 C57.5 28.6 61.5 28.8 64.5 31" />
        <path d="M53.5 36 C58 34.8 62 35.2 65 37.6" />
        <path d="M53 41 C57 40.4 60.5 41.2 63.5 43.8" />
      </g>
      <g transform="translate(106 0) scale(-1 1)">
        <g class="limbs">
          <path d="M53 30.5 C57.5 28.6 61.5 28.8 64.5 31" />
          <path d="M53.5 36 C58 34.8 62 35.2 65 37.6" />
          <path d="M53 41 C57 40.4 60.5 41.2 63.5 43.8" />
        </g>
      </g>

      <g class="body">
        <!-- 腹部：细长收尖 -->
        <path
          d="M46.5 44.8 C45.9 56 47.7 70 49.3 82.5 Q50 84.7 50.7 82.5 C52.3 70 54.1 56 53.5 44.8 Z"
        />
        <!-- 腹节环缝 -->
        <g class="segments">
          <path d="M46.6 50.5 Q50 51.6 53.4 50.5" />
          <path d="M46.5 56.5 Q50 57.6 53.5 56.5" />
          <path d="M47 62.5 Q50 63.5 53 62.5" />
          <path d="M47.6 68.5 Q50 69.4 52.4 68.5" />
          <path d="M48.2 74 Q50 74.8 51.8 74" />
        </g>
        <!-- 胸部 -->
        <ellipse cx="50" cy="37" rx="6.9" ry="9.6" />
        <!-- 头部 -->
        <ellipse cx="50" cy="25.4" rx="3.6" ry="3.4" />
      </g>

      <!-- 大复眼（背面相遇）+ 高光 -->
      <g class="eyes">
        <circle cx="46.1" cy="22.9" r="5.1" />
        <circle cx="53.9" cy="22.9" r="5.1" />
        <circle class="glint" cx="44.3" cy="20.9" r="1.3" />
        <circle class="glint" cx="55.7" cy="20.9" r="1.3" />
      </g>
    </g>
  </svg>
</template>

<style scoped>
/* 翅色为品牌色不随主题翻转；身色跟随 --text（浅色墨黑 / 深色浅白），复眼取反衬色 */
.front {
  fill: #4ea9ff;
}
.hind {
  fill: #2b7be6;
}
/* 翅痣：前后翅近端部的深色小标（蜻蜓标志性特征） */
.stag {
  fill: #123f8f;
  opacity: 0.5;
}
.body {
  fill: var(--text);
}
.segments {
  stroke: rgba(255, 255, 255, 0.5);
  stroke-width: 1.1;
  stroke-linecap: round;
  fill: none;
}
.limbs {
  stroke: var(--text);
  stroke-width: 1.5;
  stroke-linecap: round;
  fill: none;
  opacity: 0.45;
}
.eyes {
  fill: #9fd8ff;
}
.glint {
  fill: #ffffff;
  opacity: 0.7;
}

:root[data-theme='dark'] .front {
  fill: #6fb6ff;
}
:root[data-theme='dark'] .hind {
  fill: #4a90f5;
}
:root[data-theme='dark'] .eyes {
  fill: #163a63;
}
:root[data-theme='dark'] .segments {
  stroke: rgba(0, 0, 0, 0.4);
}

/* 振翅：翅组以胸（50,37）为轴沿机身垂直方向收张；≥64px 的场合（欢迎页）整体悬停浮动 */
@media (prefers-reduced-motion: no-preference) {
  .wings {
    transform-box: view-box;
    transform-origin: 50% 37%;
    animation: dfly-flutter 1.9s ease-in-out infinite;
  }
  .bob {
    animation: dfly-bob 1.9s ease-in-out infinite;
  }
  @keyframes dfly-flutter {
    0%,
    100% {
      transform: scaleX(1);
    }
    50% {
      transform: scaleX(0.84);
    }
  }
  @keyframes dfly-bob {
    0%,
    100% {
      transform: translateY(0);
    }
    50% {
      transform: translateY(-2px);
    }
  }
}
</style>
