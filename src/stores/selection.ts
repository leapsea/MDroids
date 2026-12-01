import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { useDevices } from './devices'
import { deviceName } from '../lib/format'

/**
 * 应用管理 / 文件管理共享的「当前操作设备」：两页之间切换时保持同一批设备。
 * 只保存 serial（这两页的操作都需要设备在线），掉线设备自动从 active 中剔除。
 */
export const useDeviceSelection = defineStore('deviceSelection', () => {
  const devices = useDevices()
  const serials = ref<string[]>([])

  const active = computed(() => serials.value.filter((s) => devices.online.some((d) => d.serial === s)))

  function set(list: string[]) {
    serials.value = [...new Set(list)]
  }

  /** 首次进入页面且未选择时，默认选中第一台在线设备 */
  function ensureDefault() {
    if (!active.value.length && devices.online.length) set([devices.online[0].serial!])
  }

  function nameOf(serial: string) {
    const d = devices.bySerial(serial)
    return d ? deviceName(d) : serial
  }

  return { serials, active, set, ensureDefault, nameOf }
})
