// 点阵球应用图标生成器（零依赖：手写 PNG 编码 + ICO 打包）
//
// 用法：
//   node scripts/gen-icon.mjs                 # 生成 src-tauri/icons/icon.ico（7 档尺寸各自独立渲染）
//   node scripts/gen-icon.mjs --preview-dir X # 额外把 256/32/16 的 PNG 落到 X 目录供人工预览
//   node scripts/gen-icon.mjs --dots          # 打印 GlobeLogo.vue 的点阵 SVG 片段（viewBox 64）
//
// 设计：深墨圆形底徽 + 米白点阵球（fibonacci 球面散点，正交投影，
//       背点压暗缩小制造纵深），对应 ui-redesign-consensus 第四轮定稿。

import { deflateSync } from 'node:zlib'
import { writeFileSync, mkdirSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const outPath = join(dirname(fileURLToPath(import.meta.url)), '..', 'src-tauri', 'icons', 'icon.ico')

// ------------------------------------------------- PNG 编码

const CRC_TABLE = (() => {
  const t = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    t[n] = c >>> 0
  }
  return t
})()

function crc32(buf) {
  let c = 0xffffffff
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

function chunk(type, data) {
  const len = Buffer.alloc(4)
  len.writeUInt32BE(data.length)
  const t = Buffer.from(type, 'ascii')
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(Buffer.concat([t, data])))
  return Buffer.concat([len, t, data, crc])
}

function encodePNG(w, h, rgba) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(w, 0)
  ihdr.writeUInt32BE(h, 4)
  ihdr[8] = 8 // bit depth
  ihdr[9] = 6 // color type RGBA
  const stride = w * 4
  const raw = Buffer.alloc((stride + 1) * h)
  for (let y = 0; y < h; y++) {
    raw[y * (stride + 1)] = 0 // filter: none
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride)
  }
  return Buffer.concat([
    sig,
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

// ------------------------------------------------- 点阵球几何

/** fibonacci 球面均匀散点（单位球） */
function fibSphere(n) {
  const pts = []
  const GA = Math.PI * (3 - Math.sqrt(5))
  for (let i = 0; i < n; i++) {
    const y = 1 - (2 * (i + 0.5)) / n
    const r = Math.sqrt(Math.max(0, 1 - y * y))
    const th = GA * i
    pts.push({ x: Math.cos(th) * r, y, z: Math.sin(th) * r })
  }
  return pts
}

/** 固定倾角（绕 X 再绕 Y），让螺旋纹理呈对角走向 */
function tilt(p) {
  const ax = -0.35
  const ay = 0.6
  let { x, y, z } = p
  const cx = Math.cos(ax)
  const sx = Math.sin(ax)
  ;[y, z] = [y * cx - z * sx, y * sx + z * cx]
  const cy = Math.cos(ay)
  const sy = Math.sin(ay)
  ;[x, z] = [x * cy + z * sy, -x * sy + z * cy]
  return { x, y, z }
}

/** 深度 → 点半径系数（0.80~1.08）与不透明度（前 0.70~1.00 / 背 0.28~0.52） */
const radiusK = (zn) => 0.8 + 0.28 * zn
const alphaOf = (z, zn) => (z >= 0 ? 0.7 + 0.3 * zn : 0.28 + 0.24 * zn)

// 深墨圆底徽：中心 #1E2936 → 边缘 #101821 的径向渐变
const BADGE_IN = [30, 41, 54]
const BADGE_OUT = [16, 24, 33]
const DOT_RGB = [238, 243, 246] // #EEF3F6

const SS = 4 // 超采样倍率（抗锯齿）

/**
 * 渲染一档尺寸，返回 RGBA Buffer。
 * 每档尺寸独立选点数与点径（小尺寸不是大图缩小，而是重新构图），保证 16px 也可辨。
 */
function renderSphereDot({ size, N, coverage }) {
  const W = size * SS
  const c = W / 2
  const badgeR = c - Math.max(0.5, size * 0.03) * SS
  const sphereR = badgeR * 0.78
  const dotR = sphereR * Math.sqrt(coverage / N)

  const buf = new Float64Array(W * W * 4)

  // 底徽（径向渐变圆）
  for (let y = 0; y < W; y++) {
    for (let x = 0; x < W; x++) {
      const d = Math.hypot(x + 0.5 - c, y + 0.5 - c)
      if (d > badgeR) continue
      const t = Math.min(1, d / badgeR)
      const k = t * t * (3 - 2 * t)
      const i = (y * W + x) * 4
      buf[i] = BADGE_IN[0] + (BADGE_OUT[0] - BADGE_IN[0]) * k
      buf[i + 1] = BADGE_IN[1] + (BADGE_OUT[1] - BADGE_IN[1]) * k
      buf[i + 2] = BADGE_IN[2] + (BADGE_OUT[2] - BADGE_IN[2]) * k
      buf[i + 3] = 255
    }
  }

  // 点阵（按 z 从背到前绘制）
  const pts = fibSphere(N)
    .map(tilt)
    .sort((a, b) => a.z - b.z)
  for (const p of pts) {
    const px = c + p.x * sphereR
    const py = c - p.y * sphereR // 画布 y 向下
    const zn = (p.z + 1) / 2
    const alpha = alphaOf(p.z, zn)
    const r = dotR * radiusK(zn) // dotR 已是超采样空间单位，勿再乘 SS
    const x0 = Math.max(0, Math.floor(px - r - 1))
    const x1 = Math.min(W - 1, Math.ceil(px + r + 1))
    const y0 = Math.max(0, Math.floor(py - r - 1))
    const y1 = Math.min(W - 1, Math.ceil(py + r + 1))
    for (let y = y0; y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        const d = Math.hypot(x + 0.5 - px, y + 0.5 - py)
        const cov = Math.min(1, Math.max(0, r - d + 0.5))
        if (cov <= 0) continue
        const a = cov * alpha
        const i = (y * W + x) * 4
        const ba = buf[i + 3] / 255
        const oa = a + ba * (1 - a)
        if (oa <= 0) continue
        buf[i] = (DOT_RGB[0] * a + buf[i] * ba * (1 - a)) / oa
        buf[i + 1] = (DOT_RGB[1] * a + buf[i + 1] * ba * (1 - a)) / oa
        buf[i + 2] = (DOT_RGB[2] * a + buf[i + 2] * ba * (1 - a)) / oa
        buf[i + 3] = oa * 255
      }
    }
  }

  // 超采样盒式降采样
  const out = Buffer.alloc(size * size * 4)
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let sr = 0,
        sg = 0,
        sb = 0,
        sa = 0
      for (let dy = 0; dy < SS; dy++) {
        for (let dx = 0; dx < SS; dx++) {
          const i = ((y * SS + dy) * W + x * SS + dx) * 4
          sr += buf[i]
          sg += buf[i + 1]
          sb += buf[i + 2]
          sa += buf[i + 3]
        }
      }
      const n = SS * SS
      const o = (y * size + x) * 4
      out[o] = Math.round(sr / n)
      out[o + 1] = Math.round(sg / n)
      out[o + 2] = Math.round(sb / n)
      out[o + 3] = Math.round(sa / n)
    }
  }
  return out
}

// ------------------------------------------------- ICO 打包（PNG-in-ICO，Vista+）

function packICO(entries) {
  const head = Buffer.alloc(6)
  head.writeUInt16LE(0, 0)
  head.writeUInt16LE(1, 2) // type: icon
  head.writeUInt16LE(entries.length, 4)
  const dir = Buffer.alloc(16 * entries.length)
  let offset = 6 + dir.length
  entries.forEach((e, i) => {
    const o = i * 16
    dir[o] = e.size >= 256 ? 0 : e.size // 0 表示 256
    dir[o + 1] = e.size >= 256 ? 0 : e.size
    dir.writeUInt16LE(1, o + 4) // planes
    dir.writeUInt16LE(32, o + 6) // bpp
    dir.writeUInt32LE(e.data.length, o + 8)
    dir.writeUInt32LE(offset, o + 12)
    offset += e.data.length
  })
  return Buffer.concat([head, dir, ...entries.map((e) => e.data)])
}

// 各档尺寸参数：小尺寸点少而大（保证可辨），大尺寸点密而小（呈现纹理）
const ICON_SIZES = [
  { size: 16, N: 12, coverage: 0.6 },
  { size: 24, N: 20, coverage: 0.52 },
  { size: 32, N: 36, coverage: 0.46 },
  { size: 48, N: 56, coverage: 0.42 },
  { size: 64, N: 80, coverage: 0.4 },
  { size: 128, N: 130, coverage: 0.36 },
  { size: 256, N: 190, coverage: 0.34 },
]

function main() {
  const argv = process.argv.slice(2)

  if (argv[0] === '--dots') {
    printGlobeDots()
    return
  }

  const previewIdx = argv.indexOf('--preview-dir')
  const previewDir = previewIdx >= 0 ? resolve(argv[previewIdx + 1]) : null

  const entries = ICON_SIZES.map(({ size, N, coverage }) => ({
    size,
    data: encodePNG(size, size, renderSphereDot({ size, N, coverage })),
  }))
  mkdirSync(dirname(outPath), { recursive: true })
  writeFileSync(outPath, packICO(entries))
  console.log('icon written:', outPath, `(${entries.length} sizes)`)

  if (previewDir) {
    mkdirSync(previewDir, { recursive: true })
    for (const s of [256, 32, 16]) {
      const e = entries.find((x) => x.size === s)
      writeFileSync(join(previewDir, `icon-${s}.png`), e.data)
    }
    console.log('preview:', join(previewDir, 'icon-{256,32,16}.png'))
  }
}

/** 打印 GlobeLogo.vue（viewBox 64）的点阵片段：静态球面点场 + 两条旋转点环 */
function printGlobeDots() {
  const badgeR = 30
  const sphereR = badgeR * 0.78
  const N = 64
  const coverage = 0.4
  const dotR = sphereR * Math.sqrt(coverage / N)

  const pts = fibSphere(N)
    .map(tilt)
    .sort((a, b) => a.z - b.z)
  const lines = pts.map((p) => {
    const cx = (32 + p.x * sphereR).toFixed(2)
    const cy = (32 - p.y * sphereR).toFixed(2)
    const zn = (p.z + 1) / 2
    const r = (dotR * radiusK(zn)).toFixed(2)
    const op = alphaOf(p.z, zn).toFixed(2)
    return `      <circle cx="${cx}" cy="${cy}" r="${r}" opacity="${op}" />`
  })

  const ring = (cy0, rr, m) => {
    const out = []
    for (let i = 0; i < m; i++) {
      const a = (i / m) * Math.PI * 2
      const r = i % 2 === 0 ? 1.7 : 1.3
      const op = i % 2 === 0 ? 0.95 : 0.6
      out.push(
        `        <circle cx="${(32 + rr * Math.cos(a)).toFixed(2)}" cy="${(cy0 + rr * Math.sin(a)).toFixed(2)}" r="${r}" opacity="${op}" />`,
      )
    }
    return out.join('\n')
  }

  console.log(`    <!-- 静态球面点场（fibonacci 散点，背点压暗） -->
    <g fill="#EEF3F6">
${lines.join('\n')}
    </g>

    <!-- 旋转点环 A：赤道，正向 -->
    <g class="squash squash-a">
      <g class="spin spin-a" fill="#EEF3F6">
${ring(32, sphereR * 1.04, 10)}
      </g>
    </g>

    <!-- 旋转点环 B：南纬圈，反向 -->
    <g class="squash squash-b">
      <g class="spin spin-b" fill="#EEF3F6">
${ring(42, sphereR * 0.62, 8)}
      </g>
    </g>`)
}

main()
