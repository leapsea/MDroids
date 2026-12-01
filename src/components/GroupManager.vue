<script setup lang="ts">
/**
 * 分组管理弹窗：新建、重命名、改颜色、删除分组。
 * 删除分组只解除设备归属，不影响设备本身；引用该分组的定时任务执行时会跳过它。
 */
import { ref } from 'vue'
import { ask } from '@tauri-apps/plugin-dialog'
import Modal from './Modal.vue'
import type { DeviceGroup } from '../api'
import { GROUP_COLORS, groupColor, useGroups } from '../stores/groups'
import { useToast } from '../stores/toast'

const emit = defineEmits<{ close: [] }>()
const groups = useGroups()
const toast = useToast()

const newName = ref('')
const newColor = ref<string>(GROUP_COLORS[0].key)
const editingId = ref<number | null>(null)
const editName = ref('')

async function create() {
  const name = newName.value.trim()
  if (!name) return
  try {
    await groups.save(0, name, newColor.value)
    newName.value = ''
    // 下一个新分组默认换一种颜色，便于区分
    const i = GROUP_COLORS.findIndex((c) => c.key === newColor.value)
    newColor.value = GROUP_COLORS[(i + 1) % GROUP_COLORS.length].key
  } catch (e) {
    toast.err(e)
  }
}

function startRename(g: DeviceGroup) {
  editingId.value = g.id
  editName.value = g.name
}

async function commitRename(g: DeviceGroup) {
  const name = editName.value.trim()
  editingId.value = null
  if (!name || name === g.name) return
  await groups.save(g.id, name, g.color).catch(toast.err)
}

async function setColor(g: DeviceGroup, color: string) {
  await groups.save(g.id, g.name, color).catch(toast.err)
}

async function remove(g: DeviceGroup) {
  const tip = g.uids.length ? `删除分组「${g.name}」？组内 ${g.uids.length} 台设备只会移出分组，不会被删除。` : `删除分组「${g.name}」？`
  if (!(await ask(tip, { title: '删除分组', kind: 'warning' }))) return
  await groups.remove(g.id).catch(toast.err)
}
</script>

<template>
  <Modal title="管理分组" width="520px" @close="emit('close')">
    <div class="space-y-3">
      <div class="flex gap-2">
        <input v-model="newName" class="input" placeholder="新分组名称，如：客厅电视" @keyup.enter="create" />
        <div class="flex shrink-0 items-center gap-1">
          <button
            v-for="c in GROUP_COLORS"
            :key="c.key"
            class="h-5 w-5 rounded-full ring-offset-2 ring-offset-zinc-900"
            :class="[c.dot, newColor === c.key ? 'ring-2 ring-zinc-300' : '']"
            :title="c.key"
            @click="newColor = c.key"
          />
        </div>
        <button class="btn-primary shrink-0" :disabled="!newName.trim()" @click="create">新建</button>
      </div>

      <div class="card max-h-80 overflow-auto">
        <div v-if="!groups.list.length" class="py-10 text-center text-sm text-zinc-500">
          暂无分组。新建后，在设备页选中设备点「设置分组」即可加入。
        </div>
        <div
          v-for="g in groups.list"
          :key="g.id"
          class="flex items-center gap-2 border-b border-zinc-800/60 px-3 py-2 text-sm"
        >
          <span class="h-2.5 w-2.5 shrink-0 rounded-full" :class="groupColor(g.color).dot" />
          <input
            v-if="editingId === g.id"
            v-model="editName"
            class="input !py-0.5"
            autofocus
            @keyup.enter="commitRename(g)"
            @keyup.esc="editingId = null"
            @blur="commitRename(g)"
          />
          <button v-else class="min-w-0 flex-1 truncate text-left text-zinc-100" title="点击重命名" @click="startRename(g)">
            {{ g.name }}
          </button>
          <span class="shrink-0 text-xs text-zinc-500">{{ g.uids.length }} 台</span>
          <div class="flex shrink-0 items-center gap-1">
            <button
              v-for="c in GROUP_COLORS"
              :key="c.key"
              class="h-3.5 w-3.5 rounded-full opacity-60 hover:opacity-100"
              :class="[c.dot, g.color === c.key ? '!opacity-100 ring-1 ring-zinc-300' : '']"
              @click="setColor(g, c.key)"
            />
          </div>
          <button class="shrink-0 px-1 text-zinc-500 hover:text-rose-400" title="删除分组" @click="remove(g)">✕</button>
        </div>
      </div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">完成</button>
    </template>
  </Modal>
</template>
