import { defineStore } from 'pinia'
import { ref } from 'vue'
import { errText } from '../api'

export interface Toast {
  id: number
  kind: 'ok' | 'err' | 'info' | 'shot'
  text: string
  /** kind='shot'：截图文件路径与缩略图地址 */
  path?: string
  image?: string
}

/** 截图预览在右下角的停留时间（悬停或打开右键菜单时暂停计时）；原为 8000 */
const SHOT_TOAST_MS = 5000

export const useToast = defineStore('toast', () => {
  const items = ref<Toast[]>([])
  let seq = 0
  // 自动消失计时器；悬停或打开右键菜单时暂停，离开后重新计时
  const timers = new Map<number, { handle: ReturnType<typeof setTimeout>; ms: number }>()

  function schedule(id: number, ms: number) {
    timers.set(id, { handle: setTimeout(() => dismiss(id), ms), ms })
  }
  function push(t: Omit<Toast, 'id'>, ms = 3500) {
    const id = ++seq
    items.value.push({ id, ...t })
    schedule(id, ms)
  }
  function dismiss(id: number) {
    const t = timers.get(id)
    if (t) clearTimeout(t.handle)
    timers.delete(id)
    items.value = items.value.filter((x) => x.id !== id)
  }
  function hold(id: number) {
    const t = timers.get(id)
    if (t) clearTimeout(t.handle)
  }
  function release(id: number) {
    const t = timers.get(id)
    if (t) schedule(id, t.ms)
  }

  return {
    items,
    dismiss,
    hold,
    release,
    ok: (text: string) => push({ kind: 'ok', text }),
    info: (text: string) => push({ kind: 'info', text }),
    err: (e: unknown) => push({ kind: 'err', text: errText(e) }, 6000),
    shot: (path: string, image: string) => push({ kind: 'shot', text: '截图已保存', path, image }, SHOT_TOAST_MS),
  }
})
