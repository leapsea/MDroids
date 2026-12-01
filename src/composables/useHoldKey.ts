import { onBeforeUnmount, onMounted, ref } from 'vue'

/** Android KeyEvent 动作：0 按下，1 松开 */
export type KeyAction = 0 | 1

/** 窗口关闭前等待「松开」发出的最长时间，避免连接卡住时窗口关不掉 */
const FLUSH_TIMEOUT_MS = 300

/**
 * 让按钮像实体按键一样工作：指针按下时发送「按下」，抬起时才发送「松开」，长按由设备按真实时长判定。
 * 无论以何种方式中断（指针取消、窗口失焦、投屏结束、页面卸载）都会补发「松开」，防止设备误以为按键一直按着。
 * 用法：pointerdown → press；pointerup / pointercancel / lostpointercapture → release；click → click。
 * @param sendKey 发送单个按键动作，完成后 resolve
 */
export function useHoldKey(sendKey: (action: KeyAction, keycode: number) => Promise<unknown>) {
  /** 正按住的键码，用于显示按下状态 */
  const held = ref<number | null>(null)
  // 各次 IPC 之间不保证顺序：上一条完成后再发下一条，避免「松开」先于「按下」到达
  let queue: Promise<unknown> = Promise.resolve()

  function enqueue(action: KeyAction, keycode: number) {
    queue = queue.then(() => sendKey(action, keycode)).catch(() => {})
  }

  function press(keycode: number, e: PointerEvent) {
    // 仅响应左键；macOS 的 Ctrl + 点击等同右键
    if (e.button !== 0 || e.ctrlKey || held.value !== null) return
    // 捕获指针：按住后移出按钮再松开，仍能收到抬起事件
    ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
    held.value = keycode
    enqueue(0, keycode)
  }

  /** 松开当前按住的键；可重复调用，只发送一次 */
  function release() {
    if (held.value === null) return
    const keycode = held.value
    held.value = null
    enqueue(1, keycode)
  }

  /** 指针操作已由 press / release 处理，这里只响应键盘或辅助功能触发的点击（detail 为 0），按短按处理 */
  function click(keycode: number, e: MouseEvent) {
    if (e.detail !== 0 || held.value !== null) return
    enqueue(0, keycode)
    enqueue(1, keycode)
  }

  /** 松开按键并等待发送完成，供断开投屏前调用 */
  async function flush() {
    release()
    await Promise.race([queue, new Promise((r) => setTimeout(r, FLUSH_TIMEOUT_MS))])
  }

  onMounted(() => window.addEventListener('blur', release))
  onBeforeUnmount(() => {
    window.removeEventListener('blur', release)
    release()
  })

  return { held, press, release, click, flush }
}
