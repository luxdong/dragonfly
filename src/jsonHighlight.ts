/**
 * 轻量 JSON 语法着色：正则 tokenizer 输出带 class 的 HTML 片段（供 v-html 使用）。
 * 所有文本先经 escapeHtml 再拼接，输出自身是安全的；不依赖 JSON.parse 校验，
 * 对截断/非法的"类 JSON"文本按 best-effort 着色（截断差异通常被列表 clamp 遮住）。
 * 分色规则由 global.css 的独立 token 定义（One 配色，明暗两套），
 * class 在 global.css 中（多个 scoped 组件共用，scoped 内定义互相隔离）。
 */

const HTML_ESCAPES: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
}

export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (ch) => HTML_ESCAPES[ch])
}

/** trim 后以 { 或 [ 开头即视为"类 JSON"，进入着色分支 */
export function looksLikeJson(s: string): boolean {
  const t = s.trimStart()
  return t.startsWith('{') || t.startsWith('[')
}

/** 单段着色文本长度上限：超过直接返回转义纯文本，避免超大 payload 上反复正则 */
const TOKENIZE_CAP = 100_000

/**
 * JSON token：动态值占位符（`${...}`，最高优先，含 JSON 字符串内部的占位符——
 * 字符串分支用 `\$(?!\{)` 在占位符前截断，使前后引号保持字符串色）/
 * 字符串（先行分支带 `(?=\s*:)` 前瞻 = object key，冒号不进 token 保持普通色）/
 * true|false|null / 数字。其余字符（括号、逗号、冒号等）按普通文本输出，走默认文字色。
 */
const TOKEN_RE = /\$\{[^{}]*\}|"(?:\\.|[^"\\$]|\$(?!\{))*"(?=\s*:)|"(?:\\.|[^"\\$]|\$(?!\{))*"|\b(?:true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g

function classify(token: string, after: string): string {
  if (token.startsWith('${')) return 'j-var'
  if (token.startsWith('"')) return /^\s*:/.test(after) ? 'j-key' : 'j-str'
  if (token === 'true' || token === 'false') return 'j-bool'
  if (token === 'null') return 'j-null'
  return 'j-num'
}

interface HitRange {
  start: number
  end: number
}

/** query 在 text 中的所有出现位置（不区分大小写），升序且互不重叠 */
function findHits(text: string, query: string): HitRange[] {
  const hits: HitRange[] = []
  const lower = text.toLowerCase()
  const lq = query.toLowerCase()
  let from = 0
  for (;;) {
    const idx = lower.indexOf(lq, from)
    if (idx === -1) break
    hits.push({ start: idx, end: idx + lq.length })
    from = idx + lq.length
  }
  return hits
}

/** 渲染 [start,end) 区段：整体按 JSON class 包 span，命中位置在 span 内再包 <mark> */
function renderRange(text: string, start: number, end: number, hits: HitRange[], cls: string | null): string {
  const seg = (s: number, e: number, hit: boolean): string => {
    const esc = escapeHtml(text.slice(s, e))
    if (hit) return `<mark class="hl">${esc}</mark>`
    return cls ? `<span class="${cls}">${esc}</span>` : esc
  }
  let out = ''
  let pos = start
  for (const h of hits) {
    if (h.end <= pos) continue
    if (h.start >= end) break
    const s = Math.max(h.start, pos)
    const e = Math.min(h.end, end)
    if (s > pos) out += seg(pos, s, false)
    out += seg(s, e, true)
    pos = e
  }
  if (pos < end) out += seg(pos, end, false)
  return out
}

/**
 * 着色 HTML，可选叠加搜索命中高亮：着色与 <mark> 命中同层渲染（mark 内嵌在
 * token 的 span 里），筛选词命中时 JSON 着色不失效。
 */
export function jsonHighlightHtml(text: string, query: string, cap = TOKENIZE_CAP): string {
  if (text.length > cap) return escapeHtml(text)
  const hits = query ? findHits(text, query) : []
  let html = ''
  let from = 0
  TOKEN_RE.lastIndex = 0
  for (;;) {
    const m = TOKEN_RE.exec(text)
    if (!m) break
    if (m.index > from) html += renderRange(text, from, m.index, hits, null)
    const end = m.index + m[0].length
    const cls = classify(m[0], text.slice(end, end + 12))
    html += renderRange(text, m.index, end, hits, cls)
    from = end
  }
  html += renderRange(text, from, text.length, hits, null)
  return html
}

/** 纯着色（无命中高亮） */
export function jsonToHtml(text: string, cap = TOKENIZE_CAP): string {
  return jsonHighlightHtml(text, '', cap)
}

/** 非类 JSON 文本用：纯转义 + `${...}` 占位符着色（发布输入框非 JSON payload）。
 * HTML 实体（&amp; 等）不含花括号，在转义后文本上匹配与原文等价 */
export function textWithVarsHtml(text: string, cap = TOKENIZE_CAP): string {
  if (text.length > cap) return escapeHtml(text)
  return escapeHtml(text).replace(/\$\{[^{}]*\}/g, (m) => `<span class="j-var">${m}</span>`)
}

/** 详情弹窗用：合法 JSON → 2 空格缩进 + 着色；解析失败返回 null（调用方回退纯文本） */
export function jsonPrettyColored(raw: string): string | null {
  try {
    return jsonToHtml(JSON.stringify(JSON.parse(raw), null, 2))
  } catch {
    return null
  }
}

/** pretty 缩进文本（2 空格）；超 cap 或解析失败返回 null（调用方回退原文） */
export function prettyJsonText(raw: string, cap = TOKENIZE_CAP): string | null {
  if (raw.length > cap) return null
  try {
    return JSON.stringify(JSON.parse(raw), null, 2)
  } catch {
    return null
  }
}
