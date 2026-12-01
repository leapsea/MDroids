<script setup lang="ts">
/**
 * 设备选择弹窗：应用管理、文件管理、定时任务共用。
 * - keyBy='serial'：用于即时操作，只有在线设备可选；
 * - keyBy='uid'：用于定时任务，按设备唯一标识保存，离线的已知设备也可选。
 * 支持按名称/型号/序列号/备注搜索、按在线状态与分组筛选，多选时可全选当前筛选结果（即一键选中整组）。
 */
import { computed, ref } from 'vue'
import Modal from './Modal.vue'
import type { DeviceView } from '../api'
import { useDevices } from '../stores/devices'
import { deviceAddress, deviceName } from '../lib/format'
import { groupColor, useGroups } from '../stores/groups'

const props = withDefaults(
  defineProps<{ modelValue: string[]; keyBy?: 'serial' | 'uid'; multiple?: boolean; title?: string }>(),
  { keyBy: 'serial', multiple: true, title: '选择设备' },
)
const emit = defineEmits<{ close: []; confirm: [keys: string[]] }>()
const devices = useDevices()

const groups = useGroups()
const keyword = ref('')
const filter = ref<'all' | 'online' | 'offline'>('all')
/** 分组筛选：null 表示不限 */
const groupId = ref<number | null>(null)
const picked = ref<string[]>([...props.modelValue])

const keyOf = (d: DeviceView) => (props.keyBy === 'serial' ? d.serial : d.uid)
const isOnline = (d: DeviceView) => d.state === 'device' && !!d.serial
const selectable = (d: DeviceView) => !!keyOf(d) && (props.keyBy === 'uid' || isOnline(d))

const shown = computed(() => {
  const k = keyword.value.trim().toLowerCase()
  return devices.list.filter((d) => {
    if (!keyOf(d)) return false
    if (filter.value === 'online' && !isOnline(d)) return false
    if (filter.value === 'offline' && isOnline(d)) return false
    if (groupId.value !== null && !groups.groupsOf(d.uid).some((g) => g.id === groupId.value)) return false
    if (!k) return true
    return [d.alias, d.model, d.brand, d.serial, d.address, d.uid, d.note].some((x) => x?.toLowerCase().includes(k))
  })
})
const shownKeys = computed(() => shown.value.filter(selectable).map((d) => keyOf(d)!))
const allShownPicked = computed(() => shownKeys.value.length > 0 && shownKeys.value.every((k) => picked.value.includes(k)))

function toggle(d: DeviceView) {
  if (!selectable(d)) return
  const k = keyOf(d)!
  if (!props.multiple) picked.value = [k]
  else picked.value = picked.value.includes(k) ? picked.value.filter((x) => x !== k) : [...picked.value, k]
}

/** 全选 / 取消全选：只作用于当前筛选结果，不影响筛选外已勾选的设备 */
function toggleAllShown() {
  const set = new Set(picked.value)
  if (allShownPicked.value) shownKeys.value.forEach((k) => set.delete(k))
  else shownKeys.value.forEach((k) => set.add(k))
  picked.value = [...set]
}

function confirm() {
  emit('confirm', picked.value)
  emit('close')
}
</script>

<template>
  <Modal :title="title" width="640px" @close="emit('close')">
    <div class="space-y-3">
      <div class="flex gap-2">
        <input v-model="keyword" class="input" placeholder="搜索 名称 / 型号 / 序列号 / 备注" />
        <div class="flex shrink-0 rounded-md bg-zinc-800/70 p-0.5 text-xs">
          <button
            v-for="f in [
              { v: 'all', l: '全部' },
              { v: 'online', l: '在线' },
              { v: 'offline', l: '离线' },
            ] as const"
            :key="f.v"
            class="rounded px-2.5 py-1 text-zinc-400 hover:text-zinc-100"
            :class="{ '!bg-zinc-950 !text-zinc-50': filter === f.v }"
            @click="filter = f.v"
          >
            {{ f.l }}
          </button>
        </div>
      </div>

      <div v-if="groups.list.length" class="flex flex-wrap items-center gap-1.5 text-xs">
        <span class="text-zinc-500">分组</span>
        <button
          class="rounded-full px-2.5 py-0.5 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
          :class="{ '!bg-zinc-800 !text-zinc-50': groupId === null }"
          @click="groupId = null"
        >
          不限
        </button>
        <button
          v-for="g in groups.list"
          :key="g.id"
          class="flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
          :class="{ '!bg-zinc-800 !text-zinc-50': groupId === g.id }"
          @click="groupId = g.id"
        >
          <span class="h-2 w-2 rounded-full" :class="groupColor(g.color).dot" />{{ g.name }}
        </button>
      </div>

      <div class="flex items-center justify-between text-xs text-zinc-500">
        <span>已选 {{ picked.length }} 台<template v-if="keyBy === 'serial'">（仅在线设备可选）</template></span>
        <div v-if="multiple" class="flex gap-3">
          <button class="hover:text-zinc-200 disabled:opacity-40" :disabled="!shownKeys.length" @click="toggleAllShown">
            {{ allShownPicked ? '取消全选' : '全选当前列表' }}
          </button>
          <button class="hover:text-zinc-200 disabled:opacity-40" :disabled="!picked.length" @click="picked = []">
            清空
          </button>
        </div>
      </div>

      <div class="card max-h-80 overflow-auto">
        <div v-if="!shown.length" class="py-10 text-center text-sm text-zinc-500">没有匹配的设备</div>
        <label
          v-for="d in shown"
          :key="d.key"
          class="flex items-center gap-2.5 border-b border-zinc-800/60 px-3 py-2 text-sm"
          :class="selectable(d) ? 'cursor-pointer hover:bg-zinc-800/50' : 'cursor-not-allowed opacity-40'"
        >
          <input
            :type="multiple ? 'checkbox' : 'radio'"
            class="accent-emerald-500"
            :checked="picked.includes(keyOf(d)!)"
            :disabled="!selectable(d)"
            @change="toggle(d)"
          />
          <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="isOnline(d) ? 'bg-emerald-500' : 'bg-zinc-600'" />
          <span class="w-32 shrink-0 truncate text-zinc-100" :title="deviceName(d)">{{ deviceName(d) }}</span>
          <span class="min-w-0 flex-1 truncate font-mono text-xs text-zinc-500">{{
            keyBy === 'serial' ? deviceAddress(d) : d.uid
          }}</span>
          <span v-if="d.note" class="max-w-32 truncate text-xs text-zinc-400" :title="d.note">{{ d.note }}</span>
          <span class="badge shrink-0 bg-zinc-800 text-zinc-400 uppercase">{{ d.transport }}</span>
        </label>
      </div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">取消</button>
      <button class="btn-primary" :disabled="!multiple && !picked.length" @click="confirm">
        确定{{ multiple ? `（${picked.length} 台）` : '' }}
      </button>
    </template>
  </Modal>
</template>
