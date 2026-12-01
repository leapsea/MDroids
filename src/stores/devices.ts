import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { api, type AdbStatus, type DeviceView } from '../api'

// 设备列表与缩略图时间戳。后端推送 devices:changed / thumbs:updated，前端只做被动同步。
export const useDevices = defineStore('devices', () => {
  const list = ref<DeviceView[]>([])
  const thumbs = ref<Record<string, number>>({})
  const adb = ref<AdbStatus>({ running: false, version: null, error: null })
  let started = false

  async function init() {
    if (started) return
    started = true
    await listen<DeviceView[]>('devices:changed', (e) => (list.value = e.payload))
    await listen<{ serial: string; ts: number }>('thumbs:updated', (e) => {
      thumbs.value = { ...thumbs.value, [e.payload.serial]: e.payload.ts }
    })
    await listen<AdbStatus>('adb:status', (e) => (adb.value = e.payload))
    // 启动时 server 通常在开始监听前就已就绪，错过了事件，这里主动拉取一次当前状态
    adb.value = await api.getAdbStatus()
    list.value = await api.listDevices()
  }

  const online = computed(() => list.value.filter((d) => d.state === 'device' && d.serial))
  const stats = computed(() => ({
    total: list.value.length,
    online: online.value.length,
    unauthorized: list.value.filter((d) => d.state === 'unauthorized').length,
    offline: list.value.filter((d) => d.state !== 'device' && d.state !== 'unauthorized').length,
  }))

  function bySerial(serial: string) {
    return list.value.find((d) => d.serial === serial)
  }

  return { list, thumbs, adb, online, stats, init, bySerial }
})
