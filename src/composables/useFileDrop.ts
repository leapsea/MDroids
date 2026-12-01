import { onBeforeUnmount, onMounted, ref } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWebview } from '@tauri-apps/api/webview'

/**
 * 接收从系统文件管理器（访达 / 资源管理器）拖入窗口的文件。
 * Tauri 默认在窗口层拦截文件拖放，HTML5 的 drop 事件收不到，也拿不到本地路径，必须监听原生拖放事件。
 * 整个窗口都是投放区：不按坐标判断落点，避免各平台坐标单位与缩放比例不同造成误判。
 * @param enabled 当前是否接受投放；拖动过程中状态变化也会生效
 * @param onDrop 松手后的回调，参数为本地绝对路径
 */
export function useFileDrop(enabled: () => boolean, onDrop: (paths: string[]) => void) {
  /** 正在拖入的文件数，0 表示没有可接受的拖动（用于显示投放提示） */
  const hovering = ref(0)
  let unlisten: (() => void) | null = null
  let disposed = false

  onMounted(async () => {
    // 普通浏览器中没有 Tauri 运行时，跳过监听
    if (!isTauri()) return
    const off = await getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'enter') {
        // 拖入的是文字、链接等非文件内容时 paths 为空，不提示
        hovering.value = enabled() ? payload.paths.length : 0
      } else if (payload.type === 'drop') {
        hovering.value = 0
        if (enabled() && payload.paths.length) onDrop(payload.paths)
      } else if (payload.type === 'leave') {
        hovering.value = 0
      }
    })
    // 监听注册是异步的：完成前页面可能已切走，此时立即注销，防止离开页面后仍触发上传
    if (disposed) off()
    else unlisten = off
  })

  onBeforeUnmount(() => {
    disposed = true
    unlisten?.()
  })

  return { hovering }
}
