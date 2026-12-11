// build-icon.mjs — 把 icon-round.svg 栅格化成多尺寸 PNG 并打包 icon.ico（零依赖）。
// 用法：node design/logo/build-icon.mjs
// 说明：只实现本 SVG 用到的特性 —— circle/ellipse/path(M L Q C Z) + g/circle/ellipse/path
// 的 transform(translate/rotate/scale) 继承与 fill 继承；扫描线 + 4×4 超采样抗锯齿。
import { readFileSync, writeFileSync } from 'node:fs'
import { deflateSync } from 'node:zlib'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const logoDir = dirname(fileURLToPath(import.meta.url))
const svgText = readFileSync(join(logoDir, 'icon-round.svg'), 'utf8')

// ---------- 变换 ----------
// 矩阵 [a,b,c,d,e,f]：x' = a·x + c·y + e，y' = b·x + d·y + f（SVG 约定）
const IDENT = [1, 0, 0, 1, 0, 0]
function mul(A, B) {
  return [
    A[0] * B[0] + A[2] * B[1],
    A[1] * B[0] + A[3] * B[1],
    A[0] * B[2] + A[2] * B[3],
    A[1] * B[2] + A[3] * B[3],
    A[0] * B[4] + A[2] * B[5] + A[4],
    A[1] * B[4] + A[3] * B[5] + A[5],
  ]
}
function apply(m, x, y) {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}
function parseTransform(s) {
  if (!s) return IDENT
  let m = IDENT
  const re = /(translate|rotate|scale)\s*\(([^)]*)\)/g
  for (const [, op, argStr] of s.matchAll(re)) {
    const a = argStr.trim().split(/[\s,]+/).map(Number)
    let t
    if (op === 'translate') t = [1, 0, 0, 1, a[0] || 0, a[1] || 0]
    else if (op === 'scale') t = [a[0], 0, 0, a[0], 0, 0]
    else {
      const rad = ((a[0] || 0) * Math.PI) / 180
      const cos = Math.cos(rad), sin = Math.sin(rad)
      const rot = [cos, sin, -sin, cos, 0, 0]
      if (a.length >= 3) {
        const t1 = [1, 0, 0, 1, a[1], a[2]]
        const t2 = [1, 0, 0, 1, -a[1], -a[2]]
        t = mul(t1, mul(rot, t2))
      } else t = rot
    }
    m = mul(m, t)
  }
  return m
}

// ---------- 形状 → 边表 ----------
function circleEdges(cx, cy, r, m, n = 72) {
  const pts = []
  for (let i = 0; i < n; i++) {
    const a = (i / n) * Math.PI * 2
    pts.push(apply(m, cx + Math.cos(a) * r, cy + Math.sin(a) * r))
  }
  return polygonEdges(pts)
}
function pathEdges(d, m) {
  const pts = []
  let cur = [0, 0]
  const re = /([MLQCZ])([^MLQCZ]*)/g
  const seg = (p0, p1, p2, steps) => {
    for (let i = 1; i <= steps; i++) {
      const t = i / steps, u = 1 - t
      pts.push(apply(m, u * u * p0[0] + 2 * u * t * p1[0] + t * t * p2[0], u * u * p0[1] + 2 * u * t * p1[1] + t * t * p2[1]))
    }
  }
  const cub = (p0, p1, p2, p3, steps) => {
    for (let i = 1; i <= steps; i++) {
      const t = i / steps, u = 1 - t
      const x = u*u*u*p0[0] + 3*u*u*t*p1[0] + 3*u*t*t*p2[0] + t*t*t*p3[0]
      const y = u*u*u*p0[1] + 3*u*u*t*p1[1] + 3*u*t*t*p2[1] + t*t*t*p3[1]
      pts.push(apply(m, x, y))
    }
  }
  for (const [, cmd, argStr] of d.matchAll(re)) {
    const n = argStr.trim().split(/[\s,]+/).filter(Boolean).map(Number)
    if (cmd === 'M') cur = [n[0], n[1]], pts.push(apply(m, n[0], n[1]))
    else if (cmd === 'L') cur = [n[0], n[1]], pts.push(apply(m, n[0], n[1]))
    else if (cmd === 'Q') { seg(cur, [n[0], n[1]], [n[2], n[3]], 24); cur = [n[2], n[3]] }
    else if (cmd === 'C') { cub(cur, [n[0], n[1]], [n[2], n[3]], [n[4], n[5]], 24); cur = [n[4], n[5]] }
    else if (cmd === 'Z') { if (pts.length) pts.push([...pts[0]]) }
  }
  return polygonEdges(pts)
}
function polygonEdges(pts) {
  const edges = []
  for (let i = 0; i < pts.length - 1; i++) edges.push([pts[i][0], pts[i][1], pts[i + 1][0], pts[i + 1][1]])
  // 闭合多边形：末点与首点不重合时补一条收口边（path 的 Z 已显式闭合则跳过）
  if (pts.length > 1 && (pts[0][0] !== pts[pts.length - 1][0] || pts[0][1] !== pts[pts.length - 1][1]))
    edges.push([pts[pts.length - 1][0], pts[pts.length - 1][1], pts[0][0], pts[0][1]])
  return edges
}

// ---------- 解析 SVG（本文件的规则结构） ----------
const shapes = [] // { edges, color:[r,g,b,a] }
const hex2rgb = h => [parseInt(h.slice(1, 3), 16), parseInt(h.slice(3, 5), 16), parseInt(h.slice(5, 7), 16)]
const stack = [{ m: IDENT, fill: null }]
const tagRe = /<(\/?)([a-zA-Z]+)([^>]*?)(\/?)>/g
for (const [, closing, name, attrs, selfClose] of svgText.matchAll(tagRe)) {
  const top = stack[stack.length - 1]
  if (name === 'g' && !closing) {
    const at = attrs.match(/(\w[\w-]*)="([^"]*)"/g) || []
    const obj = Object.fromEntries(at.map(s => { const i = s.indexOf('='); return [s.slice(0, i), s.slice(i + 2, -1)] }))
    stack.push({ m: mul(top.m, parseTransform(obj.transform)), fill: obj.fill || top.fill })
    continue
  }
  if (name === 'g' && closing) { stack.pop(); continue }
  const at = attrs.match(/(\w[\w-]*)="([^"]*)"/g) || []
  const obj = Object.fromEntries(at.map(s => { const i = s.indexOf('='); return [s.slice(0, i), s.slice(i + 2, -1)] }))
  const own = obj.fill && obj.fill !== 'none' ? obj.fill : top.fill
  if (!own) continue
  let edges = null
  if (name === 'circle') edges = circleEdges(+obj.cx, +obj.cy, +obj.r, top.m)
  else if (name === 'ellipse') edges = circleEdges(+obj.cx, +obj.cy, 1, top.m, 0) // 占位
  if (name === 'ellipse') {
    const pts = []
    for (let i = 0; i < 72; i++) {
      const a = (i / 72) * Math.PI * 2
      pts.push(apply(top.m, +obj.cx + Math.cos(a) * +obj.rx, +obj.cy + Math.sin(a) * +obj.ry))
    }
    edges = polygonEdges(pts)
  } else if (name === 'path') edges = pathEdges(obj.d, top.m)
  if (!edges) continue
  shapes.push({ edges, color: hex2rgb(own) })
}

// ---------- 栅格化（扫描线 + 4×4 超采样） ----------
function rasterize(size) {
  const SS = 4
  const px = new Uint8ClampedArray(size * size * 4)
  const rows = size * SS
  const k = size / 512 // viewBox 坐标 → 像素坐标
  for (const shape of shapes) {
    const s = { ...shape, edges: shape.edges.map(([x1, y1, x2, y2]) => [x1 * k, y1 * k, x2 * k, y2 * k]) }
    const cov = new Uint8Array(size * size)
    let yMin = Infinity, yMax = -Infinity
    for (const e of s.edges) { yMin = Math.min(yMin, e[1], e[3]); yMax = Math.max(yMax, e[1], e[3]) }
    const r0 = Math.max(0, Math.floor(yMin * SS)), r1 = Math.min(rows - 1, Math.ceil(yMax * SS))
    for (let sy = r0; sy <= r1; sy++) {
      const y = (sy + 0.5) / SS
      const xs = []
      for (const [x1, y1, x2, y2] of s.edges) {
        if ((y1 <= y && y2 > y) || (y2 <= y && y1 > y)) xs.push(x1 + ((y - y1) / (y2 - y1)) * (x2 - x1))
      }
      if (xs.length < 2) continue
      xs.sort((a, b) => a - b)
      for (let i = 0; i + 1 < xs.length; i += 2) {
        const sa = Math.max(0, Math.ceil(xs[i] * SS - 0.5))
        const sb = Math.min(rows - 1, Math.floor(xs[i + 1] * SS - 0.5))
        for (let sx = sa; sx <= sb; sx++) cov[Math.floor(sy / SS) * size + Math.floor(sx / SS)]++
      }
    }
    const [r, g, b] = s.color
    for (let i = 0; i < size * size; i++) {
      const a = cov[i] / (SS * SS)
      if (!a) continue
      const o = i * 4
      px[o] = px[o] * (1 - a) + r * a
      px[o + 1] = px[o + 1] * (1 - a) + g * a
      px[o + 2] = px[o + 2] * (1 - a) + b * a
      px[o + 3] = px[o + 3] * (1 - a) + 255 * a
    }
  }
  return px
}

// ---------- PNG / ICO ----------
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
  for (const byte of buf) c = CRC_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}
function chunk(type, data) {
  const head = Buffer.alloc(4)
  head.writeUInt32BE(data.length)
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data])
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(body))
  return Buffer.concat([head, body, crc])
}
function pngEncode(size, px) {
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(size, 0)
  ihdr.writeUInt32BE(size, 4)
  ihdr[8] = 8 // 位深
  ihdr[9] = 6 // RGBA
  const raw = Buffer.alloc((size * 4 + 1) * size)
  for (let y = 0; y < size; y++) {
    raw[y * (size * 4 + 1)] = 0 // filter: none
    Buffer.from(px.buffer, y * size * 4, size * 4).copy(raw, y * (size * 4 + 1) + 1)
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ])
}
function buildIco(pngs) {
  const header = Buffer.alloc(6)
  header.writeUInt16LE(0, 0)
  header.writeUInt16LE(1, 2) // ICO
  header.writeUInt16LE(pngs.length, 4)
  const dir = Buffer.alloc(16 * pngs.length)
  let offset = 6 + dir.length
  pngs.forEach((p, i) => {
    const o = i * 16
    dir[o] = p.size >= 256 ? 0 : p.size
    dir[o + 1] = p.size >= 256 ? 0 : p.size
    dir.writeUInt16LE(1, o + 4)
    dir.writeUInt16LE(32, o + 6)
    dir.writeUInt32LE(p.data.length, o + 8)
    dir.writeUInt32LE(offset, o + 12)
    offset += p.data.length
  })
  return Buffer.concat([header, dir, ...pngs.map(p => p.data)])
}

const sizes = [256, 128, 64, 48, 32, 16]
const pngs = sizes.map(size => ({ size, data: pngEncode(size, rasterize(size)) }))
const icoDir = join(logoDir, '..', '..', 'src-tauri', 'icons')
writeFileSync(join(icoDir, 'icon.ico'), buildIco(pngs))
writeFileSync(join(logoDir, 'icon-preview-256.png'), pngs[0].data)
console.log('icon.ico + icon-preview-256.png written')
