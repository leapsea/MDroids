import { onBeforeUnmount, onMounted, ref } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'

/** 鼠标距窗口右边缘多少像素内唤出工具栏 */
const EDGE_PX = 8
/** 鼠标离开工具栏后延迟隐藏的时间 */
const HIDE_DELAY_MS = 1200
/** 刚进入全屏时先展示工具栏的时间，提示用户它的位置 */
const INTRO_MS = 1500
/** macOS 原生全屏有过渡动画，resize 事件到达时 isFullscreen 可能仍是旧值，延迟复查一次 */
const RECHECK_MS = 700

/**
 * 投屏窗口的全屏工具栏：
 * - 跟踪原生窗口全屏状态（菜单 / 绿色按钮 / 快捷键进入都能识别）；
 * - 全屏时工具栏浮在右侧并自动隐藏，鼠标移到右边缘唤出，离开后延迟收起；
 * - 非全屏时工具栏常驻，visible 恒为 true。
 * @param isDragging 正在拖动触摸时不唤出，避免滑动到边缘误触发
 */
export function useFullscreenToolbar(isDragging: () => boolean = () => false) {
  const fullscreen = ref(false)
  const visible = ref(true)
  let hovering = false
  let hideTimer: ReturnType<typeof setTimeout> | null = null
  let recheckTimer: ReturnType<typeof setTimeout> | null = null
  let unlistenResize: (() => void) | null = null

  function clearHide() {
    if (hideTimer) clearTimeout(hideTimer)
    hideTimer = null
  }

  function scheduleHide(ms = HIDE_DELAY_MS) {
    clearHide()
    if (!fullscreen.value) return
    hideTimer = setTimeout(() => {
      if (!hovering && fullscreen.value) visible.value = false
    }, ms)
  }

  function show() {
    visible.value = true
    clearHide()
  }

  async function syncFullscreen() {
    const fs = await getCurrentWindow()
      .isFullscreen()
      .catch(() => false)
    if (fs === fullscreen.value) return
    fullscreen.value = fs
    if (fs) {
      // 进入全屏：先短暂展示再收起
      show()
      scheduleHide(INTRO_MS)
    } else {
      show()
    }
  }

  function onPointerMove(e: PointerEvent) {
    if (!fullscreen.value || isDragging()) return
    if (e.clientX >= window.innerWidth - EDGE_PX) {
      show()
      // 鼠标停在边缘但没进入工具栏时也要能收起
      if (!hovering) scheduleHide()
    }
  }

  /** 绑定到工具栏元素的 mouseenter / mouseleave */
  function onToolbarEnter() {
    hovering = true
    show()
  }
  function onToolbarLeave() {
    hovering = false
    scheduleHide()
  }

  onMounted(async () => {
    window.addEventListener('pointermove', onPointerMove)
    await syncFullscreen()
    unlistenResize = await getCurrentWindow().onResized(() => {
      syncFullscreen()
      if (recheckTimer) clearTimeout(recheckTimer)
      recheckTimer = setTimeout(syncFullscreen, RECHECK_MS)
    })
  })

  onBeforeUnmount(() => {
    window.removeEventListener('pointermove', onPointerMove)
    unlistenResize?.()
    clearHide()
    if (recheckTimer) clearTimeout(recheckTimer)
  })

  return { fullscreen, visible, onToolbarEnter, onToolbarLeave }
}
