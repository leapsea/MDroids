import { defineStore } from 'pinia'
import { computed, ref, watchEffect } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'

/** 用户选择的主题模式：日间 / 夜间 / 跟随系统 */
export type ThemeMode = 'light' | 'dark' | 'system'

const KEY = 'mdroids.theme'
const MODES: ThemeMode[] = ['light', 'dark', 'system']

function load(): ThemeMode {
  try {
    const v = localStorage.getItem(KEY) as ThemeMode | null
    return v && MODES.includes(v) ? v : 'system'
  } catch {
    return 'system'
  }
}

/**
 * 全局主题：选择持久化到 localStorage，最终结果写到 <html data-theme>，
 * 由 style.css 按该属性切换调色板。主窗口与投屏控制窗口各自初始化本 store，
 * 通过 storage 事件保持多窗口同步。
 */
export const useTheme = defineStore('theme', () => {
  const mode = ref<ThemeMode>(load())

  // 「自动」模式下实时跟随系统外观变化
  const media = window.matchMedia('(prefers-color-scheme: dark)')
  const systemDark = ref(media.matches)
  media.addEventListener('change', (e) => (systemDark.value = e.matches))

  const resolved = computed<'light' | 'dark'>(() =>
    mode.value === 'system' ? (systemDark.value ? 'dark' : 'light') : mode.value,
  )

  watchEffect(() => {
    document.documentElement.dataset.theme = resolved.value
  })

  // 原生标题栏同步：手动模式强制窗口外观，「自动」传 null 交还系统。
  // 窗口外观也会决定 webview 的 prefers-color-scheme，因此自动模式下 media 仍反映系统设置。
  watchEffect(() => {
    const t = mode.value === 'system' ? null : mode.value
    try {
      getCurrentWindow().setTheme(t).catch(() => {})
    } catch {
      /* 非 Tauri 环境（纯浏览器调试）忽略 */
    }
  })

  // 其他窗口改了主题时同步过来（storage 事件只在非写入方窗口触发）
  window.addEventListener('storage', (e) => {
    if (e.key === KEY) mode.value = load()
  })

  function set(m: ThemeMode) {
    mode.value = m
    try {
      localStorage.setItem(KEY, m)
    } catch {
      /* 存储不可用时仅本次会话生效 */
    }
  }

  return { mode, resolved, set }
})
