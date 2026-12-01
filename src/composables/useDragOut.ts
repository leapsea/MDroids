import { onBeforeUnmount } from 'vue'

/** 移动超过该距离（px）才视为拖动，避免影响点击 */
const DRAG_THRESHOLD = 6

/** 拖出到访达依赖 macOS 的文件承诺，其他平台不启用 */
export const canDragOut = /Mac/.test(navigator.platform)

/**
 * 把列表项拖到系统文件管理器：识别拖动手势后交给后端发起系统拖拽。
 * 不用 HTML5 拖拽：它无法提供尚未下载的文件，且会让名称文字无法选中；这里仍可双击 / 三击选中名称。
 * 用法：在拖动区域绑定 `@pointerdown="start(item, $event)"` 与 `@click.capture="onClick"`。
 * @param onDrag 确认为拖动后调用一次
 */
export function useDragOut<T>(onDrag: (item: T) => void) {
  let cleanup: (() => void) | null = null
  /** 刚发生过拖动：拦截松手时可能产生的点击，避免误进入文件夹 */
  let dragged = false

  function start(item: T, e: PointerEvent) {
    cleanup?.()
    dragged = false
    if (!canDragOut || e.button !== 0) return
    const { clientX, clientY } = e

    const onMove = (m: PointerEvent) => {
      // 按键已松开但没收到 pointerup（如在窗口外松手）
      if (!(m.buttons & 1)) return cleanup?.()
      if (Math.hypot(m.clientX - clientX, m.clientY - clientY) < DRAG_THRESHOLD) return
      cleanup?.()
      dragged = true
      window.getSelection()?.removeAllRanges()
      onDrag(item)
    }
    // 系统拖拽开始后页面收不到 pointerup，因此在发起前就移除全部监听
    cleanup = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
      cleanup = null
    }
    const end = () => cleanup?.()
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', end)
    window.addEventListener('pointercancel', end)
  }

  function onClick(e: MouseEvent) {
    if (!dragged) return
    dragged = false
    e.preventDefault()
    // 点击处理与本监听在同一元素上，stopPropagation 拦不住，需立即终止
    e.stopImmediatePropagation()
  }

  onBeforeUnmount(() => cleanup?.())

  return { start, onClick }
}
