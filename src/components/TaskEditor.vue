<script setup lang="ts">
/**
 * 定时任务编辑弹窗：定时任务页与设备定时弹窗共用。
 * 任务由有序步骤组成（类似快捷指令），可添加、拖拽 / 上下移动排序、复制、删除，并可在一台目标设备上试运行整个流程。
 * fixedUid：从单台设备打开时传入；若任务目标恰好只有这台设备，则隐藏目标设置，保持「这台设备的任务」语义。
 */
import { computed, ref, watch } from 'vue'
// import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import Modal from './Modal.vue'
import CronEditor from './CronEditor.vue'
import StepListEditor from './StepListEditor.vue'
// import TaskStepEditor from './TaskStepEditor.vue'
import DevicePicker from './DevicePicker.vue'
import { api, errText, type DeviceRunResult, type Task } from '../api'
import { useDevices } from '../stores/devices'
import { groupColor, useGroups } from '../stores/groups'
import { useToast } from '../stores/toast'
// import { usePointerSort } from '../composables/usePointerSort'
import { deviceName } from '../lib/format'
import { describeSteps } from '../lib/task'
// import { ACTION_TYPES, defaultAction, describeSteps, newStep, stepId, type ActionGroup } from '../lib/task'
// 单行为模型的导入：
// import { open } from '@tauri-apps/plugin-dialog'
// import AppInput from './AppInput.vue'
// import ActivityInput from './ActivityInput.vue'
// import { ACTION_TYPES, describeAction } from '../lib/task'
import { describeCron } from '../lib/cron'

const props = defineProps<{ task: Task; fixedUid?: string }>()
const emit = defineEmits<{ close: []; saved: [] }>()
const devices = useDevices()
const groups = useGroups()
const toast = useToast()

const editing = ref<Task>(JSON.parse(JSON.stringify(props.task)))
editing.value.targets.groupIds ??= [] // 旧任务没有分组字段
const showTargetPicker = ref(false)
const saving = ref(false)

/* ---------------- 步骤编排 ---------------- */

/*
 * 步骤增删、复制、排序与拖拽已抽取到 StepListEditor（与设备页「执行步骤」共用），原实现保留如下：
 * /** 添加步骤菜单：按分组展示行为目录 *\/
 * const showAddMenu = ref(false)
 * const addMenuGroups = computed(() => {
 *   const groupsMap = new Map<ActionGroup, typeof ACTION_TYPES>()
 *   for (const a of ACTION_TYPES) groupsMap.set(a.group, [...(groupsMap.get(a.group) ?? []), a])
 *   return [...groupsMap.entries()]
 * })
 *
 * function addStep(type: TaskAction['type']) {
 *   editing.value.steps.push(newStep(defaultAction(type)))
 *   showAddMenu.value = false
 * }
 *
 * function removeStep(i: number) {
 *   editing.value.steps.splice(i, 1)
 * }
 *
 * /** 复制步骤：深拷贝参数并生成新 id，插入到原步骤之后 *\/
 * function duplicateStep(i: number) {
 *   const src = editing.value.steps[i]
 *   editing.value.steps.splice(i + 1, 0, { ...JSON.parse(JSON.stringify(src)), id: stepId() })
 * }
 *
 * /** 将步骤从 from 移到 to（上下移动与拖拽共用） *\/
 * function moveStep(from: number, to: number) {
 *   const list = editing.value.steps
 *   if (to < 0 || to >= list.length || from === to) return
 *   const [s] = list.splice(from, 1)
 *   list.splice(to, 0, s)
 * }
 *
 * /**
 *  * 拖拽排序：基于 Pointer 事件（usePointerSort），在 Windows WebView2 下同样可用。
 *  * 拖动手柄时显示插入线，松开后移动到插入位置；靠近弹窗上下边缘时自动滚动。
 *  *\/
 * const stepList = ref<HTMLElement | null>(null)
 * const sort = usePointerSort(stepList, moveStep)
 */

/* HTML5 原生拖拽排序（已由上方 usePointerSort 取代：WebView2 默认的窗口文件拖放会拦截 HTML5 拖拽事件，且插入位置提示不明确）：
/~~
 * HTML5 原生拖拽排序（不引入新依赖）：
 * 只有在手柄上按下鼠标后该行才可拖动（dragArmed），避免影响输入框内的文字选择。
 ~~/
const dragArmed = ref<string | null>(null)
const dragFrom = ref<number | null>(null)
const dragOver = ref<number | null>(null)
function onDragStart(i: number, e: DragEvent) {
  dragFrom.value = i
  e.dataTransfer?.setData('text/plain', String(i))
  if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move'
}
function onDrop(i: number) {
  if (dragFrom.value !== null) moveStep(dragFrom.value, i)
  onDragEnd()
}
function onDragEnd() {
  dragArmed.value = dragFrom.value = dragOver.value = null
}
/~~ 手柄按下后若未开始拖动就松开，取消拖动预备状态 ~~/
function disarm() {
  if (dragFrom.value === null) dragArmed.value = null
}
onMounted(() => window.addEventListener('mouseup', disarm))
onUnmounted(() => window.removeEventListener('mouseup', disarm))
*/

/*
 * 编排风险提示（关机后仍有步骤、重启后未等待开机）已随步骤列表移入 StepListEditor：
 * /** 「关机」之后的步骤必然失败，给出提示 \/
 * const afterShutdownWarning = computed(() => {
 *   const i = editing.value.steps.findIndex((s) => s.action.type === 'shutdown')
 *   return i >= 0 && i < editing.value.steps.length - 1
 * })
 * /** 「重启」后紧跟非「等待开机」步骤时提示 \/
 * const rebootWithoutWait = computed(() =>
 *   editing.value.steps.some(
 *     (s, i) =>
 *       s.action.type === 'reboot' && i < editing.value.steps.length - 1 && editing.value.steps[i + 1].action.type !== 'waitBoot',
 *   ),
 * )
 */

/* ---------------- 试运行 ---------------- */

/**
 * 测试：在一台在线目标设备上立即完整执行一次流程，提前发现包名、坐标等错误。
 * 只测一台，避免在整组设备上操作；结果按步骤显示在各步骤下方，步骤列表变化后清除。
 */
const testSerial = ref('')
const testing = ref(false)
const testResult = ref<DeviceRunResult | null>(null)
const testError = ref('')
watch(
  () => JSON.stringify(editing.value.steps),
  () => {
    testResult.value = null
    testError.value = ''
  },
)
async function testRun() {
  const serial = testSerial.value || targetSerials.value[0]
  if (!serial || !editing.value.steps.length) return
  testing.value = true
  testResult.value = null
  testError.value = ''
  try {
    testResult.value = await api.testTaskSteps(serial, editing.value.steps)
  } catch (e) {
    testError.value = errText(e)
  } finally {
    testing.value = false
  }
}

/* 单行为模型的「测试启动」（已由上方整流程试运行取代）：
/**
 * 测试启动：在一台在线的目标设备上立即执行一次，提前发现包名 / Activity 错误。
 * 只测一台，避免在整组设备上打开应用；结果显示在输入框下方，包名或 Activity 改动后清除。
 * /
const testing = ref(false)
const testResult = ref<{ ok: boolean; text: string } | null>(null)
watch(
  () => (editing.value.action.type === 'launchApp' ? `${editing.value.action.package}|${editing.value.action.activity ?? ''}` : ''),
  () => (testResult.value = null),
)
async function testLaunch() {
  const a = editing.value.action
  const serial = targetSerials.value[0]
  if (a.type !== 'launchApp' || !serial) return
  testing.value = true
  testResult.value = null
  const name = deviceName(devices.bySerial(serial)!)
  try {
    const msg = await api.launchApp(serial, a.package.trim(), a.activity)
    testResult.value = { ok: true, text: `${name}：${msg}` }
  } catch (e) {
    testResult.value = { ok: false, text: `${name}：${String(e)}` }
  } finally {
    testing.value = false
  }
}
*/

const onlyThisDevice = computed(() => {
  const t = editing.value.targets
  return !!props.fixedUid && !t.all && !t.groupIds.length && t.uids.length === 1 && t.uids[0] === props.fixedUid
})

/** 读取应用列表用的在线设备：全部在线设备，或指定设备 ∪ 分组成员中在线的 */
const targetSerials = computed(() => {
  const t = editing.value.targets
  if (t.all) return devices.online.map((d) => d.serial!)
  const uids = new Set([...t.uids, ...t.groupIds.flatMap((id) => groups.byId(id)?.uids ?? [])])
  return devices.online.filter((d) => d.uid && uids.has(d.uid)).map((d) => d.serial!)
})

/* 单行为模型的动作类型切换与 APK 选择（已由 TaskStepEditor 与 lib/task 的 defaultAction 取代）：
function setActionType(type: TaskAction['type']) {
  const a = editing.value.action
  switch (type) {
    case 'launchApp':
    case 'stopApp':
      editing.value.action = { type, package: 'package' in a ? a.package : '' }
      break
    case 'shell':
      editing.value.action = { type, command: '' }
      break
    case 'installApk':
      editing.value.action = { type, path: '' }
      break
    default:
      editing.value.action = { type }
  }
}

async function pickApk() {
  const f = await open({ filters: [{ name: 'APK', extensions: ['apk'] }] })
  if (typeof f === 'string' && editing.value.action.type === 'installApk') editing.value.action.path = f
}
*/

function toggleGroup(id: number) {
  const t = editing.value.targets
  t.groupIds = t.groupIds.includes(id) ? t.groupIds.filter((g) => g !== id) : [...t.groupIds, id]
}

function removeUid(uid: string) {
  editing.value.targets.uids = editing.value.targets.uids.filter((u) => u !== uid)
}

/** 目标设备按 uid 保存；已不在设备列表中的 uid 原样显示 */
function uidName(uid: string) {
  const d = devices.list.find((x) => x.uid === uid)
  return d ? deviceName(d) : uid
}

async function save() {
  // 名称留空时按「时间 + 步骤摘要」自动命名，减少设备定时场景下的输入
  if (!editing.value.name.trim()) {
    editing.value.name = `${describeCron(editing.value.cron)} ${describeSteps(editing.value.steps, 2)}`
  }
  // 单行为模型的自动命名：
  // editing.value.name = `${describeCron(editing.value.cron)} ${describeAction(editing.value.action)}`
  saving.value = true
  try {
    await api.saveTask(editing.value)
    toast.ok('已保存')
    emit('saved')
    emit('close')
  } catch (e) {
    toast.err(e)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Modal :title="editing.id ? '编辑任务' : '新建任务'" width="880px" @close="emit('close')">
    <div class="space-y-4">
      <div>
        <span class="label">执行时间</span>
        <CronEditor v-model="editing.cron" />
      </div>
      <div>
        <div class="mb-1.5 flex items-center gap-2">
          <span class="label !mb-0">步骤（同一台设备上按顺序执行，设备之间并发）</span>
          <div class="ml-auto flex items-center gap-2">
            <select v-if="targetSerials.length > 1" v-model="testSerial" class="input !w-40 !py-1 text-xs" title="测试设备">
              <option value="">{{ deviceName(devices.bySerial(targetSerials[0])!) }}</option>
              <option v-for="s in targetSerials.slice(1)" :key="s" :value="s">{{ deviceName(devices.bySerial(s)!) }}</option>
            </select>
            <button
              class="btn-ghost !py-1 text-xs"
              :disabled="testing || !editing.steps.length || !targetSerials.length"
              :title="targetSerials.length ? '在所选设备上立即完整执行一次（不写执行记录）' : '目标设备都不在线，无法测试'"
              @click="testRun"
            >
              {{ testing ? '测试中…' : '测试流程' }}
            </button>
          </div>
        </div>
        <StepListEditor v-model:steps="editing.steps" :serials="targetSerials" :results="testResult?.steps" />
        <div v-if="testError" class="mt-1.5 text-xs break-all text-rose-400">✕ {{ testError }}</div>
        <div v-else-if="testResult" class="mt-1.5 text-xs" :class="testResult.ok ? 'text-emerald-400' : 'text-rose-400'">
          {{ testResult.label }}：{{ testResult.ok ? '全部步骤成功' : `第 ${(testResult.failedStep ?? 0) + 1} 步失败` }}，耗时
          {{ (testResult.durationMs / 1000).toFixed(1) }}s
        </div>
      </div>
      <!-- 单行为模型的动作编辑区（已由上方步骤列表取代）：
      <div>
        <span class="label">动作</span>
        <div class="flex gap-2">
          <select
            class="input !w-44"
            :value="editing.action.type"
            @change="setActionType(($event.target as HTMLSelectElement).value as TaskAction['type'])"
          >
            <option v-for="a in ACTION_TYPES" :key="a.value" :value="a.value">{{ a.label }}</option>
          </select>
          <AppInput
            v-if="editing.action.type === 'launchApp' || editing.action.type === 'stopApp'"
            v-model="editing.action.package"
            :serials="targetSerials"
          />
          <input
            v-else-if="editing.action.type === 'shell'"
            v-model="editing.action.command"
            class="input font-mono"
            placeholder="input keyevent 26"
          />
          <template v-else-if="editing.action.type === 'installApk'">
            <input v-model="editing.action.path" class="input font-mono" placeholder="APK 路径" />
            <button class="btn-ghost" @click="pickApk">选择</button>
          </template>
        </div>
      </div>
      <div v-if="editing.action.type === 'launchApp'" class="-mt-2 flex">
        <!~~ 电视应用、无桌面图标的系统应用需要指定入口页面才能启动 ~~>
        <ActivityInput
          :model-value="editing.action.activity ?? ''"
          :package="editing.action.package"
          :serials="targetSerials"
          @update:model-value="(v) => editing.action.type === 'launchApp' && (editing.action.activity = v.trim() || undefined)"
        />
        <button
          class="btn-ghost ml-2 shrink-0"
          :disabled="testing || !editing.action.package.trim() || !targetSerials.length"
          :title="targetSerials.length ? `在 ${deviceName(devices.bySerial(targetSerials[0])!)} 上立即启动一次` : '目标设备都不在线，无法测试'"
          @click="testLaunch"
        >
          {{ testing ? '启动中…' : '测试' }}
        </button>
      </div>
      <div
        v-if="editing.action.type === 'launchApp' && testResult"
        class="-mt-2 text-xs break-all"
        :class="testResult.ok ? 'text-emerald-400' : 'text-rose-400'"
      >
        {{ testResult.ok ? '✓' : '✕' }} {{ testResult.text }}
      </div>
      -->
      <div>
        <span class="label">名称（可留空，自动按时间与动作命名）</span>
        <input v-model="editing.name" class="input" placeholder="如：每天凌晨重启" />
      </div>

      <div v-if="onlyThisDevice" class="text-xs text-zinc-500">目标：{{ uidName(fixedUid!) }}</div>
      <div v-else>
        <span class="label">目标设备（分组按执行时的成员计算，与指定设备取并集）</span>
        <label class="flex items-center gap-2 text-sm">
          <input v-model="editing.targets.all" type="checkbox" class="accent-emerald-500" />执行时所有在线设备
        </label>
        <div v-if="!editing.targets.all && groups.list.length" class="mt-2 flex flex-wrap items-center gap-1.5">
          <span class="text-xs text-zinc-500">分组</span>
          <button
            v-for="g in groups.list"
            :key="g.id"
            class="badge cursor-pointer gap-1 border"
            :class="
              editing.targets.groupIds.includes(g.id)
                ? groupColor(g.color).badge + ' border-transparent'
                : 'border-zinc-700 bg-transparent text-zinc-400 hover:text-zinc-200'
            "
            @click="toggleGroup(g.id)"
          >
            {{ editing.targets.groupIds.includes(g.id) ? '✓ ' : '' }}{{ g.name }}
          </button>
        </div>
        <div v-if="!editing.targets.all" class="mt-2 flex flex-wrap items-center gap-1.5">
          <span v-if="groups.list.length" class="text-xs text-zinc-500">设备</span>
          <span
            v-for="uid in editing.targets.uids"
            :key="uid"
            class="badge cursor-pointer gap-1 bg-zinc-800 text-zinc-200 hover:bg-zinc-700"
            :title="`${uid}（点击移除）`"
            @click="removeUid(uid)"
            >{{ uidName(uid) }} ✕</span
          >
          <span v-if="!editing.targets.uids.length" class="text-xs text-zinc-500">未选择设备</span>
          <button class="btn-ghost !py-1 text-xs" @click="showTargetPicker = true">选择设备…</button>
        </div>
      </div>

      <label class="flex items-center gap-2 text-sm">
        <input v-model="editing.enabled" type="checkbox" class="accent-emerald-500" />启用
      </label>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">取消</button>
      <button class="btn-primary" :disabled="saving" @click="save">保存</button>
    </template>
  </Modal>

  <DevicePicker
    v-if="showTargetPicker"
    :model-value="editing.targets.uids"
    key-by="uid"
    title="选择目标设备"
    @confirm="(uids) => (editing.targets.uids = uids)"
    @close="showTargetPicker = false"
  />
</template>
