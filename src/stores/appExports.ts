import { defineStore } from 'pinia'
import { ref } from 'vue'
import { api } from '../api'
import { useToast } from './toast'

export interface AppExport {
  status: 'running' | 'done'
  /** 完成比例 0–1；null 表示拿不到安装包大小 */
  progress: number | null
}

/** 成功后按钮上对勾的停留时间 */
const DONE_MS = 2000

/**
 * 应用导出状态，按包名记录。
 * 放在 store 而不是页面内：切换页面再回来仍能看到进度，也避免对同一个包重复导出、同时写同一个文件。
 */
export const useAppExports = defineStore('appExports', () => {
  const items = ref<Record<string, AppExport>>({})
  const toast = useToast()

  const isRunning = (pkg: string) => items.value[pkg]?.status === 'running'

  async function run(serial: string, pkg: string, dir: string) {
    if (isRunning(pkg)) return
    items.value[pkg] = { status: 'running', progress: null }
    // 取回响应式代理：既用于更新进度，也用于识别条目是否仍属于本次导出
    const item = items.value[pkg]
    try {
      const files = await api.exportApp(serial, pkg, dir, (p) => {
        // 总大小未知，或实际字节超出总大小时，按拿不到进度处理
        item.progress = p.total && p.bytes <= p.total ? p.bytes / p.total : null
      })
      item.status = 'done'
      // 单个 APK 提示文件路径；分包应用会导出到以包名命名的子目录，提示该目录
      const path = files.length === 1 ? files[0] : files[0].replace(/[\\/][^\\/]*$/, '')
      toast.ok(files.length === 1 ? `导出成功：${path}` : `导出成功，共 ${files.length} 个文件：${path}`)
      setTimeout(() => {
        if (items.value[pkg] === item) delete items.value[pkg]
      }, DONE_MS)
    } catch (e) {
      delete items.value[pkg]
      toast.err(e)
    }
  }

  return { items, isRunning, run }
})
