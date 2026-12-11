/**
 * JS 侧颜色常量：内联样式 / SVG 无法引用 CSS 变量时的唯一来源。
 * 修改数值时必须同步 `src/styles/global.css` 中对应的
 * --primary / --success / --warning / --danger / --idle。
 */
export const PRIMARY = '#2b7be6'
export const IDLE_COLOR = '#9aa4ad'

/** 连接状态 → 颜色（连接列表圆点、工作区状态条共用） */
export const STATUS_COLORS: Record<string, string> = {
  connected: '#00b17e', // --success
  connecting: '#e6a23c', // --warning
  reconnecting: '#e6a23c',
  error: '#e02020', // --danger
  idle: IDLE_COLOR,
  disconnected: IDLE_COLOR,
}
