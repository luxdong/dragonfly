/**
 * MQTT 通配符匹配。三处共用同一规则：前端筛选/订阅高亮（此处），
 * 与 Rust 侧 db.rs `topic_match` SQL 函数（筛选查询与导出）保持语义一致。
 * 规则：空 pattern 或单独 `#` 全匹配；`#` 匹配剩余所有层级；`+` 匹配恰好一个层级。
 */
export function topicMatch(filter: string, topic: string): boolean {
  if (filter === '#' || filter === '') return true
  const fs = filter.split('/')
  const ts = topic.split('/')
  for (let i = 0; i < fs.length; i++) {
    if (fs[i] === '#') return true
    if (fs[i] === '+') continue
    if (fs[i] !== ts[i]) return false
  }
  return fs.length === ts.length
}

/**
 * 两个过滤器是否可能命中同一个主题（静态重叠判定）。
 * 用于退订提示：退订一条宽过滤器后，若仍有更窄的活跃订阅与之重叠，
 * MQTT 按订阅并集投递，该类消息不会停。
 * 规则：任一方为 `#` 重叠；逐层比较，字面量不同即不重叠，`+` 兼容任意单层；
 * 一方耗尽时，剩余层级只有以 `#` 开头才重叠（`a/#` 连父级 `a` 也命中）。
 */
export function filtersOverlap(a: string, b: string): boolean {
  if (a === '#' || b === '#') return true
  const as = a.split('/')
  const bs = b.split('/')
  const n = Math.max(as.length, bs.length)
  for (let i = 0; i < n; i++) {
    const x = as[i]
    const y = bs[i]
    if (x === '#' || y === '#') return true
    if (x === undefined || y === undefined) {
      const rest = x === undefined ? bs.slice(i) : as.slice(i)
      return rest[0] === '#'
    }
    if (x === '+' || y === '+' || x === y) continue
    return false
  }
  return true
}
