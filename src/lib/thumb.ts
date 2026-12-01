// Tauri 2 自定义协议 URL：Windows 走 http://<scheme>.localhost，其它平台 <scheme>://localhost
const isWindows = navigator.userAgent.includes('Windows')

export function thumbUrl(serial: string, ts: number): string {
  const path = encodeURIComponent(serial)
  return isWindows ? `http://thumb.localhost/${path}?t=${ts}` : `thumb://localhost/${path}?t=${ts}`
}
