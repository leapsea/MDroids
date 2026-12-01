import { errText } from '../api'

/** 单台设备的执行结果 */
export interface Outcome<T> {
  serial: string
  ok: boolean
  value?: T
  error?: string
}

/**
 * 在多台设备上并发执行同一操作（限制并发数，避免同时压垮 adb server），
 * 单台失败不影响其他设备，结果顺序与 serials 一致。
 */
export async function runBatch<T>(
  serials: string[],
  fn: (serial: string) => Promise<T>,
  concurrency = 8,
): Promise<Outcome<T>[]> {
  const out: Outcome<T>[] = new Array(serials.length)
  let next = 0
  async function worker() {
    while (next < serials.length) {
      const i = next++
      const serial = serials[i]
      try {
        out[i] = { serial, ok: true, value: await fn(serial) }
      } catch (e) {
        out[i] = { serial, ok: false, error: errText(e) }
      }
    }
  }
  await Promise.all(Array.from({ length: Math.min(concurrency, serials.length) }, worker))
  return out
}

/** 汇总文案：全部成功 / 部分失败（附第一条错误）；name 用于把序列号换成设备名 */
export function summarize(
  label: string,
  results: { serial: string; ok: boolean; error?: string; output?: string }[],
  name: (serial: string) => string = (s) => s,
): { ok: boolean; text: string } {
  const failed = results.filter((r) => !r.ok)
  if (!failed.length) return { ok: true, text: `${label}：${results.length} 台全部成功` }
  const first = failed[0]
  return {
    ok: false,
    text: `${label}：成功 ${results.length - failed.length} / 失败 ${failed.length}（${name(first.serial)}：${first.error ?? first.output ?? '未知错误'}）`,
  }
}
