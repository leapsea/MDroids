import { shallowRef } from 'vue'

/**
 * 「飞入下载中心」动画：从触发按钮位置抛出一个圆点，沿弧线飞到右上角下载中心图标，落地后图标弹跳。
 * 目标元素由 DownloadCenter 挂载时注册；每个页面的 PageHeader 都有一个实例，切页时自动替换。
 */
const target = shallowRef<HTMLElement | null>(null)

/** 动画时长随飞行距离变化，限制在可感知但不拖沓的范围内 */
const MIN_MS = 550
const MAX_MS = 900

export interface Point {
  x: number
  y: number
}

function centerOf(r: DOMRect | Point): Point {
  return 'width' in r ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : r
}

function bump(el: HTMLElement) {
  el.animate(
    [{ transform: 'scale(1)' }, { transform: 'scale(1.28)' }, { transform: 'scale(0.94)' }, { transform: 'scale(1)' }],
    { duration: 420, easing: 'ease-out' },
  )
}

/** 圆点：单个任务显示下载箭头，多个任务显示数量 */
function createDot(count: number): HTMLElement {
  const dot = document.createElement('div')
  dot.style.cssText =
    'width:28px;height:28px;border-radius:9999px;display:flex;align-items:center;justify-content:center;' +
    'background:#059669;color:#fff;font:600 12px/1 system-ui,sans-serif;box-shadow:0 6px 18px rgba(5,150,105,.45);'
  dot.innerHTML =
    count > 1
      ? String(count > 99 ? '99+' : count)
      : '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2v9M4 7.5 8 11.5 12 7.5M3 14h10"/></svg>'
  return dot
}

export function useFlyToDownloads() {
  function register(el: HTMLElement | null) {
    target.value = el
  }

  function unregister(el: HTMLElement | null) {
    if (target.value === el) target.value = null
  }

  /**
   * 执行飞入动画，动画结束（或无法播放）时 resolve。
   * 横向用 ease-in、纵向用 ease-out，两条独立缓动叠加出先升后平移的弧线。
   */
  async function fly(from: DOMRect | Point | null | undefined, count = 1): Promise<void> {
    const el = target.value
    if (!el) return
    const reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    if (!from || reduce) {
      bump(el)
      return
    }
    const s = centerOf(from)
    const t = centerOf(el.getBoundingClientRect())
    const dx = t.x - s.x
    const dy = t.y - s.y
    const duration = Math.min(MAX_MS, Math.max(MIN_MS, Math.hypot(dx, dy) * 0.8))

    // 外层负责横向位移，内层负责纵向位移与缩放
    const outer = document.createElement('div')
    outer.style.cssText = `position:fixed;left:${s.x}px;top:${s.y}px;z-index:70;pointer-events:none;`
    const inner = document.createElement('div')
    inner.style.cssText = 'transform:translate(-50%,-50%);'
    inner.appendChild(createDot(count))
    outer.appendChild(inner)
    document.body.appendChild(outer)

    try {
      const x = outer.animate([{ transform: 'translateX(0)' }, { transform: `translateX(${dx}px)` }], {
        duration,
        easing: 'cubic-bezier(0.55, 0, 0.9, 0.5)',
        fill: 'forwards',
      })
      inner.animate(
        [
          { transform: 'translate(-50%,-50%) translateY(0) scale(0.6)', opacity: 0.9 },
          { transform: `translate(-50%,-50%) translateY(${dy * 0.25}px) scale(1.15)`, opacity: 1, offset: 0.18 },
          { transform: `translate(-50%,-50%) translateY(${dy}px) scale(0.45)`, opacity: 0.75 },
        ],
        { duration, easing: 'cubic-bezier(0.1, 0.6, 0.4, 1)', fill: 'forwards' },
      )
      await x.finished
    } catch {
      // 动画被中断（如窗口隐藏）时直接收尾
    } finally {
      outer.remove()
    }
    // 落地时目标可能已随切页替换，取最新的目标元素
    if (target.value) bump(target.value)
  }

  return { register, unregister, fly }
}
