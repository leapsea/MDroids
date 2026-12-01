export function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v.toFixed(v >= 100 ? 0 : 1)} ${units[i]}`
}

export function fmtTime(ms: number | null | undefined): string {
  if (!ms) return '-'
  const d = new Date(ms)
  const p = (x: number) => String(x).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

export function deviceName(d: {
  alias: string
  model: string
  serial: string | null
  address?: string | null
  uid: string | null
}): string {
  return d.alias || d.model || d.address || d.serial || d.uid || '未知设备'
}

/** 设备地址展示：优先解析后的 ip:port，不直接暴露 adb 的 mDNS 服务名 */
export function deviceAddress(d: { serial: string | null; address?: string | null; uid: string | null }): string {
  return d.address || d.serial || d.uid || ''
}

/** 剩余时间等短时长：45 秒 / 3 分 12 秒 / 1 小时 5 分 */
export function fmtDuration(secs: number): string {
  if (!Number.isFinite(secs) || secs < 0) return '-'
  const s = Math.round(secs)
  if (s < 60) return `${s} 秒`
  if (s < 3600) return `${Math.floor(s / 60)} 分 ${s % 60} 秒`
  return `${Math.floor(s / 3600)} 小时 ${Math.floor((s % 3600) / 60)} 分`
}
