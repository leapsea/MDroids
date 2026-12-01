<script setup lang="ts">
/**
 * 定时任务页：任务列表（步骤摘要、cron、目标、执行状态）与执行记录。
 * 执行记录可展开查看每台设备每一步的结果、耗时与失败位置；执行中的任务通过 tasks:progress 事件显示进度。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ask } from '@tauri-apps/plugin-dialog'
import PageHeader from '../components/PageHeader.vue'
import TableHead from '../components/TableHead.vue'
import TaskEditor from '../components/TaskEditor.vue'
import { api, type StepProgress, type Task, type TaskRun } from '../api'
import { useToast } from '../stores/toast'
import { fmtTime } from '../lib/format'
import { useTable } from '../composables/useTable'
import { useGroups } from '../stores/groups'
import { copyTask, describeSteps, newStep, newTask as makeTask } from '../lib/task'
// import { describeAction as describe, newTask as makeTask } from '../lib/task'
import { describeCron } from '../lib/cron'

const toast = useToast()
const tasks = ref<Task[]>([])
const runs = ref<TaskRun[]>([])
/** 编辑弹窗：编辑逻辑在 TaskEditor，与设备定时弹窗共用 */
const editing = ref<Task | null>(null)
const expandedRun = ref<number | null>(null)
const unlisteners: UnlistenFn[] = []
// let unlisten: UnlistenFn | null = null

/**
 * 执行中的任务进度：taskId → (serial → 最近完成的步骤)。
 * 由 tasks:progress 事件累积，tasks:run（执行结束）时清除该任务。
 */
const progress = ref(new Map<number, Map<string, StepProgress>>())
/** 执行中的任务 id（含其他入口触发的定时执行） */
const running = ref(new Set<number>())

/** 进度文案：各设备已完成步骤数之和 / 总步骤数之和 */
function progressText(taskId: number) {
  const m = progress.value.get(taskId)
  if (!m?.size) return '执行中…'
  let done = 0
  let total = 0
  for (const p of m.values()) {
    done += p.index + 1
    total += p.total
  }
  return `执行中 ${done}/${total}`
}

function onProgress(p: StepProgress) {
  running.value.add(p.taskId)
  const m = progress.value.get(p.taskId) ?? new Map<string, StepProgress>()
  m.set(p.serial, p)
  progress.value.set(p.taskId, m)
}

function onRunFinished(r: TaskRun) {
  running.value.delete(r.taskId)
  progress.value.delete(r.taskId)
  load()
}

const table = useTable<Task>('tasks', tasks, [
  { key: 'name', label: '名称', width: 160, flex: true, sort: (t) => t.name },
  { key: 'steps', label: '步骤', width: 260, sort: (t) => describeSteps(t.steps) },
  // { key: 'action', label: '动作', width: 220, sort: (t) => describe(t.action) },
  { key: 'cron', label: '执行时间', width: 160, sort: (t) => t.cron },
  {
    key: 'targets',
    label: '目标',
    width: 140,
    sort: (t) => (t.targets.all ? Infinity : t.targets.uids.length + (t.targets.groupIds?.length ?? 0) * 1000),
  },
  // 停用的任务没有下次执行时间，排到最后
  { key: 'next', label: '下次执行', width: 160, sort: (t) => (t.enabled ? t.nextRunAt : null) },
  { key: 'last', label: '上次执行', width: 160, sort: (t) => t.lastRunAt },
  { key: 'ops', label: '操作', width: 290, align: 'right', fixed: true },
  // { key: 'ops', label: '操作', width: 240, align: 'right', fixed: true },
])

async function load() {
  tasks.value = await api.listTasks()
  runs.value = await api.listTaskRuns(50)
  running.value = new Set(await api.listRunningTasks())
}

function newTask() {
  editing.value = makeTask({ cron: '0 9 * * *', steps: [newStep({ type: 'launchApp', package: '' })] })
  // editing.value = makeTask({ cron: '0 9 * * *', action: { type: 'launchApp', package: '' } })
}

function edit(t: Task) {
  editing.value = t
}

/** 复制：以原任务内容打开新建弹窗，修改后保存为新任务；不保存则不产生任何数据 */
function duplicate(t: Task) {
  editing.value = copyTask(t)
}

const groups = useGroups()

/** 列表「目标」列：全部 / 分组名 + 指定设备数；已删除的分组不计入 */
function describeTargets(t: Task) {
  if (t.targets.all) return '全部在线设备'
  const names = (t.targets.groupIds ?? []).map((id) => groups.byId(id)?.name).filter(Boolean)
  const parts = [...names, t.targets.uids.length ? `${t.targets.uids.length} 台设备` : '']
  return parts.filter(Boolean).join(' + ') || '未选择'
}

async function remove(t: Task) {
  if (!(await ask(`删除任务「${t.name}」？`, { title: '删除任务', kind: 'warning' }))) return
  await api.deleteTask(t.id)
  load()
}

async function toggleEnabled(t: Task) {
  await api.setTaskEnabled(t.id, !t.enabled)
  load()
}

/** 立即执行：等待整个流程结束（可能含等待开机等长步骤），期间按钮显示进度 */
async function runNow(t: Task) {
  running.value.add(t.id)
  try {
    const r = await api.runTaskNow(t.id)
    toast.ok(`执行完成：成功 ${r.success} 台，失败 ${r.failed} 台`)
    load()
  } catch (e) {
    toast.err(e)
  } finally {
    running.value.delete(t.id)
    progress.value.delete(t.id)
  }
}

/** 记录中某次执行的耗时 */
function secs(ms: number) {
  return `${(ms / 1000).toFixed(1)}s`
}

onMounted(async () => {
  unlisteners.push(await listen<TaskRun>('tasks:run', (e) => onRunFinished(e.payload)))
  unlisteners.push(await listen<StepProgress>('tasks:progress', (e) => onProgress(e.payload)))
  load().catch(toast.err)
})
onUnmounted(() => unlisteners.forEach((u) => u()))
/* 单行为模型的立即执行与事件监听：
async function runNow(t: Task) {
  try {
    const r = await api.runTaskNow(t.id)
    toast.ok(`执行完成：成功 ${r.success}，失败 ${r.failed}`)
    load()
  } catch (e) {
    toast.err(e)
  }
}

onMounted(async () => {
  unlisten = await listen('tasks:run', () => load())
  load().catch(toast.err)
})
onUnmounted(() => unlisten?.())
*/
</script>

<template>
  <PageHeader title="定时任务" sub="按 cron 定时对设备按顺序执行一组步骤；应用未运行期间错过的触发不会补跑">
    <button class="btn-primary" @click="newTask">新建任务</button>
  </PageHeader>

  <!-- 任务列表与执行记录各自在卡片内滚动，按内容高度分配剩余空间 -->
  <div class="flex min-h-0 flex-1 flex-col gap-6 p-6">
    <div class="card min-h-32 overflow-auto">
      <table class="grid-table" :style="table.style">
        <TableHead :table="table" />
        <tbody>
          <tr v-for="t in table.sorted" :key="t.id">
            <td class="truncate text-zinc-100" :title="t.name"><span>{{ t.name }}</span></td>
            <td class="truncate text-zinc-300" :title="describeSteps(t.steps, 99)">
              <span><span class="mr-1 text-xs text-zinc-500">{{ t.steps.length }} 步</span>{{ describeSteps(t.steps) }}</span>
            </td>
            <!-- <td class="truncate text-zinc-300" :title="describe(t.action)"><span>{{ describe(t.action) }}</span></td> -->
            <td class="truncate text-xs" :title="t.cron"><span>{{ describeCron(t.cron) }}</span></td>
            <td class="truncate text-xs" :title="describeTargets(t)"><span>{{ describeTargets(t) }}</span></td>
            <td class="text-xs text-zinc-400"><span>{{ t.enabled ? fmtTime(t.nextRunAt) : '已停用' }}</span></td>
            <td class="text-xs text-zinc-500"><span>{{ fmtTime(t.lastRunAt) }}</span></td>
            <td class="text-right">
              <div class="flex justify-end gap-1.5">
                <button class="btn-ghost !px-2 !py-1 text-xs" :disabled="running.has(t.id)" @click="runNow(t)">
                  {{ running.has(t.id) ? progressText(t.id) : '立即执行' }}
                </button>
                <button class="btn-ghost !px-2 !py-1 text-xs" @click="toggleEnabled(t)">
                  {{ t.enabled ? '停用' : '启用' }}
                </button>
                <button class="btn-ghost !px-2 !py-1 text-xs" @click="edit(t)">编辑</button>
                <button class="btn-ghost !px-2 !py-1 text-xs" title="以此任务为模板新建" @click="duplicate(t)">复制</button>
                <button class="btn-danger !px-2 !py-1 text-xs" @click="remove(t)">删除</button>
              </div>
            </td>
          </tr>
          <tr v-if="!tasks.length">
            <td colspan="7" class="py-10 text-center text-zinc-500">暂无任务</td>
          </tr>
        </tbody>
      </table>
    </div>

    <div class="card flex min-h-40 flex-col">
      <div class="shrink-0 border-b border-zinc-800 px-4 py-2.5 text-sm font-semibold text-zinc-100">执行记录</div>
      <div class="min-h-0 divide-y divide-zinc-800/60 overflow-auto">
        <div v-for="r in runs" :key="r.id" class="px-4 py-2 text-sm">
          <button
            class="flex w-full items-center gap-3 text-left"
            @click="expandedRun = expandedRun === r.id ? null : r.id"
          >
            <span class="w-40 text-xs text-zinc-500">{{ fmtTime(r.startedAt) }}</span>
            <span class="flex-1 text-zinc-200">{{ r.taskName }}</span>
            <span class="text-xs text-emerald-400">成功 {{ r.success }}</span>
            <span class="text-xs" :class="r.failed ? 'text-rose-400' : 'text-zinc-500'">失败 {{ r.failed }}</span>
          </button>
          <!-- 逐设备、逐步骤的结果；无结构化结果（如无在线设备）时回退显示文本摘要 -->
          <div v-if="expandedRun === r.id && r.devices.length" class="mt-2 max-h-80 space-y-2 overflow-auto">
            <div v-for="d in r.devices" :key="d.serial" class="rounded bg-zinc-950 p-2 text-xs">
              <div class="mb-1 flex items-center gap-2">
                <span :class="d.ok ? 'text-emerald-400' : 'text-rose-400'">{{ d.ok ? '✓' : '✕' }}</span>
                <span class="text-zinc-200">{{ d.label }}</span>
                <span class="text-zinc-500">{{ d.serial }}</span>
                <span v-if="d.failedStep !== null" class="text-rose-400">第 {{ d.failedStep + 1 }} 步失败</span>
                <span class="ml-auto text-zinc-500">{{ secs(d.durationMs) }}</span>
              </div>
              <div
                v-for="st in d.steps"
                :key="st.index"
                class="flex gap-2 py-0.5 pl-4"
                :class="{ 'rounded bg-rose-950/40': !st.ok && !st.skipped }"
              >
                <span class="w-5 shrink-0 text-right text-zinc-600">{{ st.index + 1 }}</span>
                <span class="w-4 shrink-0" :class="st.skipped ? 'text-zinc-600' : st.ok ? 'text-emerald-400' : 'text-rose-400'">
                  {{ st.skipped ? '–' : st.ok ? '✓' : '✕' }}
                </span>
                <span class="w-56 shrink-0 truncate" :class="st.skipped ? 'text-zinc-600' : 'text-zinc-300'" :title="st.summary">
                  {{ st.summary }}
                </span>
                <span class="w-14 shrink-0 text-right text-zinc-500">{{ st.skipped ? '' : secs(st.durationMs) }}</span>
                <span class="min-w-0 flex-1 break-all text-zinc-500">{{ st.skipped ? '已跳过' : st.output }}</span>
              </div>
            </div>
          </div>
          <pre
            v-else-if="expandedRun === r.id"
            class="mt-2 max-h-48 overflow-auto rounded bg-zinc-950 p-2 text-xs whitespace-pre-wrap text-zinc-400"
            >{{ r.detail }}</pre
          >
        </div>
        <div v-if="!runs.length" class="py-8 text-center text-sm text-zinc-500">暂无记录</div>
      </div>
    </div>
  </div>

  <TaskEditor v-if="editing" :task="editing" @saved="load" @close="editing = null" />
</template>
