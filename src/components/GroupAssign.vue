<script setup lang="ts">
/**
 * 为多台设备设置分组：每个分组显示三态（全部在组 / 部分在组 / 都不在组），
 * 点击即加入或移出，立即保存。也可在此直接新建分组并加入。
 */
import { ref } from 'vue'
import Modal from './Modal.vue'
import type { DeviceGroup } from '../api'
import { GROUP_COLORS, groupColor, useGroups } from '../stores/groups'
import { useToast } from '../stores/toast'

const props = defineProps<{ uids: string[] }>()
const emit = defineEmits<{ close: [] }>()
const groups = useGroups()
const toast = useToast()
const newName = ref('')
const busy = ref<number | null>(null)

function state(g: DeviceGroup): 'all' | 'some' | 'none' {
  const n = props.uids.filter((u) => g.uids.includes(u)).length
  return n === 0 ? 'none' : n === props.uids.length ? 'all' : 'some'
}

/** 全部在组时移出；部分或都不在时全部加入 */
async function toggle(g: DeviceGroup) {
  busy.value = g.id
  try {
    if (state(g) === 'all') await groups.removeMembers(g.id, props.uids)
    else await groups.addMembers(g.id, props.uids)
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
  }
}

async function createAndAdd() {
  const name = newName.value.trim()
  if (!name) return
  try {
    const color = GROUP_COLORS[groups.list.length % GROUP_COLORS.length].key
    await groups.save(0, name, color)
    const g = groups.list.find((x) => x.name === name)
    if (g) await groups.addMembers(g.id, props.uids)
    newName.value = ''
  } catch (e) {
    toast.err(e)
  }
}
</script>

<template>
  <Modal :title="`设置分组（${uids.length} 台设备）`" width="440px" @close="emit('close')">
    <div class="space-y-3">
      <div class="card max-h-72 overflow-auto">
        <div v-if="!groups.list.length" class="py-8 text-center text-sm text-zinc-500">还没有分组，在下方新建</div>
        <button
          v-for="g in groups.list"
          :key="g.id"
          class="flex w-full items-center gap-2.5 border-b border-zinc-800/60 px-3 py-2 text-left text-sm hover:bg-zinc-800/50 disabled:opacity-50"
          :disabled="busy === g.id"
          @click="toggle(g)"
        >
          <!-- 三态勾选框：全部 ✓ / 部分 − / 无 -->
          <span
            class="flex h-4 w-4 shrink-0 items-center justify-center rounded border text-[11px] leading-none"
            :class="state(g) === 'none' ? 'border-zinc-600' : 'border-emerald-500 bg-emerald-600 text-white'"
            >{{ state(g) === 'all' ? '✓' : state(g) === 'some' ? '−' : '' }}</span
          >
          <span class="h-2.5 w-2.5 shrink-0 rounded-full" :class="groupColor(g.color).dot" />
          <span class="min-w-0 flex-1 truncate text-zinc-100">{{ g.name }}</span>
          <span class="shrink-0 text-xs text-zinc-500">{{ g.uids.length }} 台</span>
        </button>
      </div>
      <div class="flex gap-2">
        <input v-model="newName" class="input" placeholder="新建分组并加入" @keyup.enter="createAndAdd" />
        <button class="btn-ghost shrink-0" :disabled="!newName.trim()" @click="createAndAdd">新建并加入</button>
      </div>
      <p class="text-xs text-zinc-500">一台设备可同时属于多个分组；点击分组即加入或移出，立即生效。</p>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">完成</button>
    </template>
  </Modal>
</template>
