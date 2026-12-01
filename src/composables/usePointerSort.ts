/**
 * @description 基于 Pointer 事件的列表拖拽排序。
 *
 * 不使用 HTML5 原生 Drag & Drop 的原因：
 * - Tauri 在 Windows（WebView2）上默认开启窗口级文件拖放（dragDropEnabled），会拦截 HTML5 拖拽事件，导致排序失效；
 * - 原生拖拽的 dragover 在子元素间频繁触发，目标位置提示不稳定。
 *
 * 用法：在手柄上 `@pointerdown="sort.start(i, $event)"`；列表容器绑定 `ref`，每行带 `data-sort-item`。
 * 拖动中 `dropSlot` 为插入位置（0…n，表示插到第 slot 行之前），用于渲染插入线；松开时回调 onMove(from, to)。
 */
import { onUnmounted, ref, type Ref } from 'vue'

/** 拖动阈值（px）：小于该距离视为点击，不触发排序 */
const DRAG_THRESHOLD = 4
/** 指针靠近滚动容器边缘多少像素时自动滚动 */
const AUTO_SCROLL_EDGE = 40
/** 自动滚动每帧的像素数 */
const AUTO_SCROLL_STEP = 12

export function usePointerSort(container: Ref<HTMLElement | null>, onMove: (from: number, to: number) => void) {
  /** 正在拖动的行序号 */
  const dragging = ref<number | null>(null)
  /** 插入位置：0…n；与拖动行原位置等价（from 或 from+1）时为 null，不显示插入线 */
  const dropSlot = ref<number | null>(null)

  let startY = 0
  let lastY = 0
  let from = -1
  let active = false
  let raf = 0

  /** 最近的可滚动祖先（弹窗内容区），用于拖到边缘时自动滚动 */
  function scrollParent(): HTMLElement | null {
    let el = container.value?.parentElement ?? null
    while (el) {
      const oy = getComputedStyle(el).overflowY
      if ((oy === 'auto' || oy === 'scroll') && el.scrollHeight > el.clientHeight) return el
      el = el.parentElement
    }
    return null
  }

  /** 根据指针纵坐标计算插入位置：落在某行上半部分 → 插到该行之前 */
  function computeSlot(y: number): number {
    const rows = [...(container.value?.querySelectorAll<HTMLElement>('[data-sort-item]') ?? [])]
    for (let i = 0; i < rows.length; i++) {
      const r = rows[i].getBoundingClientRect()
      if (y < r.top + r.height / 2) return i
    }
    return rows.length
  }

  function update() {
    const slot = computeSlot(lastY)
    dropSlot.value = slot === from || slot === from + 1 ? null : slot
  }

  /** 指针靠近滚动容器上下边缘时持续滚动，并刷新插入位置 */
  function autoScroll() {
    const sp = scrollParent()
    if (sp && active) {
      const r = sp.getBoundingClientRect()
      if (lastY < r.top + AUTO_SCROLL_EDGE) sp.scrollTop -= AUTO_SCROLL_STEP
      else if (lastY > r.bottom - AUTO_SCROLL_EDGE) sp.scrollTop += AUTO_SCROLL_STEP
      update()
    }
    raf = requestAnimationFrame(autoScroll)
  }

  function onPointerMove(e: PointerEvent) {
    lastY = e.clientY
    if (!active) {
      if (Math.abs(e.clientY - startY) < DRAG_THRESHOLD) return
      active = true
      dragging.value = from
      document.body.style.userSelect = 'none'
      document.body.style.cursor = 'grabbing'
      raf = requestAnimationFrame(autoScroll)
    }
    update()
  }

  function onPointerUp() {
    if (active && dropSlot.value !== null) {
      // 插入位置在原位置之后时，移除原行后目标序号需减一
      const slot = dropSlot.value
      onMove(from, slot > from ? slot - 1 : slot)
    }
    cleanup()
  }

  function cleanup() {
    window.removeEventListener('pointermove', onPointerMove)
    window.removeEventListener('pointerup', onPointerUp)
    window.removeEventListener('pointercancel', cleanup)
    cancelAnimationFrame(raf)
    if (active) {
      document.body.style.userSelect = ''
      document.body.style.cursor = ''
    }
    active = false
    from = -1
    dragging.value = dropSlot.value = null
  }

  /** 在手柄上按下指针时调用 */
  function start(index: number, e: PointerEvent) {
    if (e.button !== 0) return
    e.preventDefault() // 阻止选中文字
    cleanup()
    from = index
    startY = lastY = e.clientY
    window.addEventListener('pointermove', onPointerMove)
    window.addEventListener('pointerup', onPointerUp)
    window.addEventListener('pointercancel', cleanup)
  }

  // 组件卸载时移除全局监听，避免泄露
  onUnmounted(cleanup)

  return { dragging, dropSlot, start }
}
