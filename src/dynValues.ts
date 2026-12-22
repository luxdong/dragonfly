/**
 * 动态值占位符：发布时把 `${...}` 占位符替换为真实值。
 * - 语法统一为 `name` 或 `name:arg`；未知生成器名 / 参数非法时占位符原样保留
 * - `${env.key}` 读应用内环境变量（settings 页维护），缺失时保留占位符并收集进 missingEnv，
 *   由调用方决定是否中断发送
 * - `${seq}` 自增序号：应用内存计数，每次解析 +1，重启归零
 * - 日期时间取本地时区；时间戳为 Unix 毫秒 / 秒
 */

export type EnvMap = Record<string, string>

/** 占位符整体（内容不含花括号），如 `${env.DEVICE_ID}`、`${number:1-100}` */
const PLACEHOLDER_RE = /\$\{([^{}]*)\}/g

export interface DynResolveResult {
  /** 替换完成后的文本（缺失环境变量等未解析项原样保留） */
  text: string
  /** 未定义的应用内环境变量名（去重） */
  missingEnv: string[]
}

// ---------------------------------------------------------------- generators

/** UUID v4：优先 crypto.randomUUID（WebView2 现代版可用），降级手写 */
function genUuid(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID()
  }
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 0x0f) | 0x40
  bytes[8] = (bytes[8] & 0x3f) | 0x80
  const hex = [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}

/** [min, max] 闭区间随机整数；参数非法返回 undefined */
function genNumber(arg: string | undefined): string | undefined {
  let lo = 0
  let hi = 100
  if (arg !== undefined && arg !== '') {
    const m = /^(-?\d+)\s*-\s*(-?\d+)$/.exec(arg.replace(/\s/g, ''))
    if (!m) return undefined
    lo = Number(m[1])
    hi = Number(m[2])
    if (!Number.isSafeInteger(lo) || !Number.isSafeInteger(hi)) return undefined
  }
  if (lo > hi) [lo, hi] = [hi, lo]
  return String(lo + Math.floor(Math.random() * (hi - lo + 1)))
}

const ALNUM = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'

/** 随机字母数字串，长度缺省 8，clamp 1–1024；参数非法返回 undefined */
function genString(arg: string | undefined): string | undefined {
  let len = 8
  if (arg !== undefined && arg !== '') {
    if (!/^\d+$/.test(arg)) return undefined
    len = Number(arg)
  }
  len = Math.min(1024, Math.max(1, len))
  let out = ''
  for (let i = 0; i < len; i++) out += ALNUM[Math.floor(Math.random() * ALNUM.length)]
  return out
}

/** 自增序号：从 1 开始，每次解析 +1（应用内存计数，重启归零） */
let seqCounter = 0
function genSeq(): string {
  return String(++seqCounter)
}

function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

/** 本地日期 yyyy-MM-dd */
function genDate(d: Date): string {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`
}

/** 本地时间 HH:mm:ss */
function genTime(d: Date): string {
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`
}

// ---------------------------------------------------------------- resolve

/** 解析单个占位符内容；返回 undefined = 无法解析（原样保留） */
function resolveOne(content: string, env: EnvMap, missing: Set<string>): string | undefined {
  const idx = content.indexOf(':')
  const name = (idx === -1 ? content : content.slice(0, idx)).trim()
  const arg = idx === -1 ? undefined : content.slice(idx + 1).trim()
  switch (name) {
    case 'env': {
      // ${env.key}；arg 即变量名，原样区分大小写，不做 trim 内部清理
      if (arg === undefined || arg === '') return undefined
      if (Object.prototype.hasOwnProperty.call(env, arg)) return env[arg]
      missing.add(arg)
      return undefined
    }
    case 'uuid':
      return genUuid()
    case 'number':
      return genNumber(arg)
    case 'string':
      return genString(arg)
    case 'seq':
      return genSeq()
    case 'date':
      return genDate(new Date())
    case 'time':
      return genTime(new Date())
    case 'datetime':
      return `${genDate(new Date())} ${genTime(new Date())}`
    case 'timestamp':
      if (arg === 's') return String(Math.floor(Date.now() / 1000))
      if (arg === 'ms' || arg === undefined || arg === '') return String(Date.now())
      return undefined
    default:
      return undefined
  }
}

/** 把文本中的全部占位符替换为真实值；缺失环境变量名收集进 missingEnv */
export function resolveDynamicValues(text: string, env: EnvMap): DynResolveResult {
  const missing = new Set<string>()
  const out = text.replace(PLACEHOLDER_RE, (raw, content: string) => resolveOne(content, env, missing) ?? raw)
  return { text: out, missingEnv: [...missing] }
}

/** 插入面板用：生成占位符文本（随机整数/随机字符串带面板参数） */
export function makePlaceholder(kind: 'env' | 'uuid' | 'seq' | 'number' | 'string' | 'date' | 'time' | 'datetime' | 'tsms' | 'tss', arg?: string): string {
  switch (kind) {
    case 'env': return `\${env.${arg ?? ''}}`
    case 'number': return `\${number:${arg ?? '0-100'}}`
    case 'string': return `\${string:${arg ?? '8'}}`
    case 'tsms': return '${timestamp:ms}'
    case 'tss': return '${timestamp:s}'
    default: return `\${${kind}}`
  }
}
