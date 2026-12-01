import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { api, type DeviceGroup } from '../api'

/**
 * 分组标签配色：只用 style.css 中做了日 / 夜主题映射的色系，保证两种主题下都清晰。
 * key 持久化到数据库，class 只在前端使用。
 */
export const GROUP_COLORS = [
  { key: 'emerald', dot: 'bg-emerald-500', badge: 'bg-emerald-900 text-emerald-300' },
  { key: 'sky', dot: 'bg-sky-500', badge: 'bg-sky-900 text-sky-300' },
  { key: 'amber', dot: 'bg-amber-500', badge: 'bg-amber-900 text-amber-300' },
  { key: 'rose', dot: 'bg-rose-500', badge: 'bg-rose-900 text-rose-300' },
  { key: 'zinc', dot: 'bg-zinc-500', badge: 'bg-zinc-800 text-zinc-300' },
] as const

export function groupColor(key: string) {
  return GROUP_COLORS.find((c) => c.key === key) ?? GROUP_COLORS[GROUP_COLORS.length - 1]
}

/**
 * 设备分组：全量缓存在前端（数量小），后端每次修改返回完整列表并广播 groups:changed，
 * 主窗口与其他窗口据此同步。
 */
export const useGroups = defineStore('groups', () => {
  const list = ref<DeviceGroup[]>([])
  let started = false

  async function init() {
    if (started) return
    started = true
    await listen<DeviceGroup[]>('groups:changed', (e) => (list.value = e.payload))
    list.value = await api.listGroups()
  }

  /** uid → 所属分组，供卡片标签与筛选使用 */
  const byUid = computed(() => {
    const m = new Map<string, DeviceGroup[]>()
    for (const g of list.value) for (const u of g.uids) m.set(u, [...(m.get(u) ?? []), g])
    return m
  })
  const groupsOf = (uid: string | null | undefined) => (uid ? (byUid.value.get(uid) ?? []) : [])
  const byId = (id: number) => list.value.find((g) => g.id === id)

  async function save(id: number, name: string, color: string) {
    list.value = await api.saveGroup(id, name, color)
  }
  async function remove(id: number) {
    list.value = await api.deleteGroup(id)
  }
  async function addMembers(groupId: number, uids: string[]) {
    list.value = await api.addGroupMembers(groupId, uids)
  }
  async function removeMembers(groupId: number, uids: string[]) {
    list.value = await api.removeGroupMembers(groupId, uids)
  }

  return { list, init, groupsOf, byId, save, remove, addMembers, removeMembers }
})
