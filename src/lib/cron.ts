/**
 * cron 表达式与可视化表单之间的转换（5 段：分 时 日 月 周）。
 * 只识别表单能生成的几种形态，其余一律视为「自定义」，原样保留，不做有损改写。
 * 星期使用英文缩写（Mon…Sun）：后端 cron 库的数字星期从周日 = 1 开始，与常见 crontab 不同，用名称可避免歧义。
 */

export type CronMode = 'daily' | 'weekly' | 'monthly' | 'hourly' | 'minutely' | 'custom'

export interface CronForm {
  mode: CronMode
  hour: number
  minute: number
  /** weekly：选中的星期，Mon…Sun */
  weekdays: string[]
  /** monthly：每月第几天 */
  day: number
  /** hourly / minutely：间隔 */
  every: number
  /** custom：原始表达式 */
  expr: string
}

export const WEEKDAYS = [
  { key: 'Mon', label: '一' },
  { key: 'Tue', label: '二' },
  { key: 'Wed', label: '三' },
  { key: 'Thu', label: '四' },
  { key: 'Fri', label: '五' },
  { key: 'Sat', label: '六' },
  { key: 'Sun', label: '日' },
]

const NUM = /^\d+$/
const pad = (n: number) => String(n).padStart(2, '0')

export function defaultForm(): CronForm {
  return { mode: 'daily', hour: 4, minute: 0, weekdays: ['Mon'], day: 1, every: 1, expr: '0 4 * * *' }
}

/** 展开星期字段：Mon-Fri / Mon,Wed → [Mon…]；无法识别返回 null */
function parseWeekdays(field: string): string[] | null {
  const keys = WEEKDAYS.map((w) => w.key.toLowerCase())
  const out = new Set<string>()
  for (const part of field.split(',')) {
    const [a, b] = part.toLowerCase().split('-')
    const ia = keys.indexOf(a)
    const ib = b === undefined ? ia : keys.indexOf(b)
    if (ia < 0 || ib < 0 || ib < ia) return null
    for (let i = ia; i <= ib; i++) out.add(WEEKDAYS[i].key)
  }
  return WEEKDAYS.map((w) => w.key).filter((k) => out.has(k))
}

export function parseCron(expr: string): CronForm {
  const f: CronForm = { ...defaultForm(), mode: 'custom', expr: expr.trim() }
  const p = expr.trim().split(/\s+/)
  if (p.length !== 5) return f
  const [mi, h, d, mo, w] = p
  if (mo !== '*') return f
  // 每 N 分钟
  if (h === '*' && d === '*' && w === '*' && (mi === '*' || /^\*\/\d+$/.test(mi))) {
    return { ...f, mode: 'minutely', every: mi === '*' ? 1 : Number(mi.slice(2)) }
  }
  if (!NUM.test(mi)) return f
  const minute = Number(mi)
  // 每 N 小时的第 M 分
  if (d === '*' && w === '*' && (h === '*' || /^\*\/\d+$/.test(h))) {
    return { ...f, mode: 'hourly', minute, every: h === '*' ? 1 : Number(h.slice(2)) }
  }
  if (!NUM.test(h)) return f
  const hour = Number(h)
  if (d === '*' && w === '*') return { ...f, mode: 'daily', hour, minute }
  if (d === '*') {
    const weekdays = parseWeekdays(w)
    return weekdays?.length ? { ...f, mode: 'weekly', hour, minute, weekdays } : f
  }
  if (w === '*' && NUM.test(d)) return { ...f, mode: 'monthly', hour, minute, day: Number(d) }
  return f
}

export function buildCron(f: CronForm): string {
  const m = f.minute
  const h = f.hour
  switch (f.mode) {
    case 'daily':
      return `${m} ${h} * * *`
    case 'weekly': {
      // 保持周一到周日的顺序，周一至周五合并为区间，便于阅读
      const days = WEEKDAYS.map((w) => w.key).filter((k) => f.weekdays.includes(k))
      const field = days.join(',') === 'Mon,Tue,Wed,Thu,Fri' ? 'Mon-Fri' : days.join(',') || 'Mon'
      return `${m} ${h} * * ${field}`
    }
    case 'monthly':
      return `${m} ${h} ${f.day} * *`
    case 'hourly':
      return `${m} ${f.every <= 1 ? '*' : `*/${f.every}`} * * *`
    case 'minutely':
      return `${f.every <= 1 ? '*' : `*/${f.every}`} * * * *`
    case 'custom':
      return f.expr.trim()
  }
}

/** 列表中展示的中文描述；无法识别时返回原表达式 */
export function describeCron(expr: string): string {
  const f = parseCron(expr)
  const t = `${pad(f.hour)}:${pad(f.minute)}`
  switch (f.mode) {
    case 'daily':
      return `每天 ${t}`
    case 'weekly': {
      const names = f.weekdays.map((k) => WEEKDAYS.find((w) => w.key === k)!.label)
      const label = f.weekdays.join(',') === 'Mon,Tue,Wed,Thu,Fri' ? '工作日' : `每周${names.join('、')}`
      return `${label} ${t}`
    }
    case 'monthly':
      return `每月 ${f.day} 日 ${t}`
    case 'hourly':
      return f.every <= 1 ? `每小时第 ${f.minute} 分` : `每 ${f.every} 小时（第 ${f.minute} 分）`
    case 'minutely':
      return f.every <= 1 ? '每分钟' : `每 ${f.every} 分钟`
    case 'custom':
      return expr
  }
}
