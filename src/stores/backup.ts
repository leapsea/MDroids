import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { api, type BackupProgress } from '../api'

// 全局备份进度：key = jobId/serial
export const useBackup = defineStore('backup', () => {
  const items = ref<Record<string, BackupProgress>>({})
  let started = false

  async function init() {
    if (started) return
    started = true
    await listen<BackupProgress>('backup:progress', (e) => {
      const p = e.payload
      items.value = { ...items.value, [`${p.jobId}/${p.serial}`]: p }
    })
  }

  const list = computed(() => Object.values(items.value))
  const running = computed(() => list.value.filter((p) => p.status === 'running'))

  function clearFinished() {
    const next: Record<string, BackupProgress> = {}
    for (const [k, v] of Object.entries(items.value)) if (v.status === 'running') next[k] = v
    items.value = next
  }

  async function cancel(jobId: string) {
    await api.cancelBackup(jobId)
  }

  return { items, list, running, init, clearFinished, cancel }
})
