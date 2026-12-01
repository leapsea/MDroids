<script setup lang="ts">
/**
 * 单台设备的定时任务：定时重启、定时执行命令等，本质是目标为该设备的定时任务，
 * 与「定时任务」页共用同一套数据与调度。这里列出：
 * - 直接指定了这台设备的任务（可新建、编辑、启停、删除）；
 * - 通过「全部设备」或所属分组作用到它的任务（只读，到定时任务页管理）。
 */
import { computed, onMounted, ref } from 'vue'
import { ask } from '@tauri-apps/plugin-dialog'
import Modal from './Modal.vue'
import TaskEditor from './TaskEditor.vue'
import { api, type DeviceView, type Task } from '../api'
import { useGroups } from '../stores/groups'
import { useToast } from '../stores/toast'
import { deviceName, fmtTime } from '../lib/format'
import { describeSteps, newStep, newTask } from '../lib/task'
import { describeCron } from '../lib/cron'

const props = defineProps<{ device: DeviceView }>()
const emit = defineEmits<{ close: [] }>()
const groups = useGroups()
const toast = useToast()

const uid = props.device.uid!
const tasks = ref<Task[]>([])
const editing = ref<Task | null>(null)

const direct = computed(() => tasks.value.filter((t) => !t.targets.all && t.targets.uids.includes(uid)))
const inherited = computed(() => {
  const myGroups = new Set(groups.groupsOf(uid).map((g) => g.id))
  return tasks.value
    .filter((t) => !direct.value.includes(t))
    .filter((t) => t.targets.all || (t.targets.groupIds ?? []).some((id) => myGroups.has(id)))
})

/** 继承来源说明：全部设备 / 分组名 */
function via(t: Task) {
  if (t.targets.all) return '全部设备'
  return (t.targets.groupIds ?? [])
    .map((id) => groups.byId(id))
    .filter((g) => g && g.uids.includes(uid))
    .map((g) => `分组「${g!.name}」`)
    .join('、')
}

async function load() {
  tasks.value = await api.listTasks().catch((e) => {
    toast.err(e)
    return []
  })
}

/** 快捷新建：单步骤任务，可在编辑器中继续追加步骤 */
function addReboot() {
  editing.value = newTask({ cron: '0 4 * * *', steps: [newStep({ type: 'reboot' })] }, uid)
}
function addShell() {
  editing.value = newTask({ cron: '0 9 * * *', steps: [newStep({ type: 'shell', command: '' })] }, uid)
}
/* 单行为模型的快捷新建：
function addReboot() {
  editing.value = newTask({ cron: '0 4 * * *', action: { type: 'reboot' } }, uid)
}
function addShell() {
  editing.value = newTask({ cron: '0 9 * * *', action: { type: 'shell', command: '' } }, uid)
}
*/

async function toggle(t: Task) {
  await api.setTaskEnabled(t.id, !t.enabled).catch(toast.err)
  load()
}

async function remove(t: Task) {
  // 任务还指定了其他设备时，只把本设备移出，不影响其他设备
  const others = t.targets.uids.filter((u) => u !== uid)
  const shared = others.length > 0 || (t.targets.groupIds ?? []).length > 0
  const tip = shared ? `从任务「${t.name}」中移除本设备？任务对其他设备保持不变。` : `删除任务「${t.name}」？`
  if (!(await ask(tip, { title: shared ? '移除设备' : '删除任务', kind: 'warning' }))) return
  try {
    if (shared) await api.saveTask({ ...t, targets: { ...t.targets, uids: others, groupIds: t.targets.groupIds ?? [] } })
    else await api.deleteTask(t.id)
  } catch (e) {
    toast.err(e)
  }
  load()
}

onMounted(load)
</script>

<template>
  <Modal :title="`定时任务 · ${deviceName(device)}`" width="640px" @close="emit('close')">
    <div class="space-y-4">
      <div class="flex flex-wrap gap-2">
        <button class="btn-primary" @click="addReboot">＋ 定时重启</button>
        <button class="btn-ghost" @click="addShell">＋ 定时执行</button>
        <span class="self-center text-xs text-zinc-500">可添加多个；应用未运行期间错过的时间点不会补跑</span>
      </div>

      <div class="card">
        <div v-if="!direct.length" class="py-8 text-center text-sm text-zinc-500">这台设备还没有专属的定时任务</div>
        <div
          v-for="t in direct"
          :key="t.id"
          class="flex items-center gap-3 border-b border-zinc-800/60 px-3 py-2.5 text-sm"
          :class="{ 'opacity-50': !t.enabled }"
        >
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-2">
              <span class="font-medium text-zinc-100">{{ describeCron(t.cron) }}</span>
              <span class="truncate text-zinc-300" :title="describeSteps(t.steps, 99)">{{ describeSteps(t.steps) }}</span>
            </div>
            <div class="truncate text-xs text-zinc-500">
              {{ t.name }} · {{ t.enabled ? `下次 ${fmtTime(t.nextRunAt)}` : '已停用' }}
              <template v-if="t.targets.uids.length > 1"> · 共 {{ t.targets.uids.length }} 台设备</template>
            </div>
          </div>
          <button class="btn-ghost !px-2 !py-1 text-xs" @click="toggle(t)">{{ t.enabled ? '停用' : '启用' }}</button>
          <button class="btn-ghost !px-2 !py-1 text-xs" @click="editing = t">编辑</button>
          <button class="btn-danger !px-2 !py-1 text-xs" @click="remove(t)">删除</button>
        </div>
      </div>

      <div v-if="inherited.length">
        <span class="label">同样作用于这台设备（在「定时任务」页管理）</span>
        <div class="card">
          <div
            v-for="t in inherited"
            :key="t.id"
            class="flex items-center gap-3 border-b border-zinc-800/60 px-3 py-2 text-sm"
            :class="{ 'opacity-50': !t.enabled }"
          >
            <span class="text-zinc-200">{{ describeCron(t.cron) }}</span>
            <span class="min-w-0 flex-1 truncate text-zinc-400" :title="describeSteps(t.steps, 99)">{{ describeSteps(t.steps) }}</span>
            <span class="shrink-0 text-xs text-zinc-500">来自{{ via(t) }}</span>
          </div>
        </div>
      </div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">完成</button>
    </template>
  </Modal>

  <TaskEditor v-if="editing" :task="editing" :fixed-uid="uid" @saved="load" @close="editing = null" />
</template>
