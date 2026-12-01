<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { ask, open } from '@tauri-apps/plugin-dialog'
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import PageHeader from '../components/PageHeader.vue'
import DeviceCard from '../components/DeviceCard.vue'
import Modal from '../components/Modal.vue'
import BackupDialog from '../components/BackupDialog.vue'
import BackupPanel from '../components/BackupPanel.vue'
import GroupManager from '../components/GroupManager.vue'
import GroupAssign from '../components/GroupAssign.vue'
import DeviceSchedule from '../components/DeviceSchedule.vue'
import TaskEditor from '../components/TaskEditor.vue'
import AppInput from '../components/AppInput.vue'
import ActivityInput from '../components/ActivityInput.vue'
import TaskStepEditor from '../components/TaskStepEditor.vue'
import PairDialog from '../components/PairDialog.vue'
import { api, type BatchResult, type DeviceView, type Task, type TaskAction, type TaskStep } from '../api'
import { ACTION_TYPES, defaultAction, newStep, newTask, type ActionGroup } from '../lib/task'
import { useDevices } from '../stores/devices'
import { useDeviceSelection } from '../stores/selection'
import { groupColor, useGroups } from '../stores/groups'
import { useToast } from '../stores/toast'
import { deviceAddress, deviceName } from '../lib/format'
import { thumbUrl } from '../lib/thumb'

const devices = useDevices()
const toast = useToast()
const router = useRouter()
const selection = useDeviceSelection()

/** 从设备卡片进入应用 / 文件管理：以该设备作为操作设备 */
function openIn(path: '/apps' | '/files', d: DeviceView) {
  selection.set([d.serial!])
  router.push(path)
}

const groups = useGroups()
const keyword = ref('')
const filter = ref<'all' | 'online' | 'offline'>('all')
/** 分组筛选：all 全部 / none 未分组 / 分组 id */
const groupFilter = ref<'all' | 'none' | number>('all')
const selected = ref<Set<string>>(new Set())
const showGroupManager = ref(false)
const showGroupAssign = ref(false)

const groupCount = (id: number) => devices.list.filter((d) => groups.byId(id)?.uids.includes(d.uid ?? '')).length
const ungroupedCount = computed(() => devices.list.filter((d) => !groups.groupsOf(d.uid).length).length)

const shown = computed(() => {
  const k = keyword.value.trim().toLowerCase()
  return devices.list.filter((d) => {
    if (filter.value === 'online' && d.state !== 'device') return false
    if (filter.value === 'offline' && d.state === 'device') return false
    if (groupFilter.value === 'none' && groups.groupsOf(d.uid).length) return false
    if (typeof groupFilter.value === 'number' && !groups.groupsOf(d.uid).some((g) => g.id === groupFilter.value))
      return false
    if (!k) return true
    return [d.alias, d.model, d.brand, d.serial, d.address, d.uid, d.note].some((x) => x?.toLowerCase().includes(k))
  })
})

const selectedSerials = computed(() =>
  devices.list.filter((d) => selected.value.has(d.key) && d.state === 'device' && d.serial).map((d) => d.serial!),
)
/**
 * 批量新建定时任务的目标：
 * 当前筛选为某分组且恰好选中了该组全部设备时，目标设为「分组」（执行时按分组当前成员解析，之后加入的设备自动生效）；
 * 否则目标为所选设备（按 uid 固定）。编辑器中仍可调整目标。
 */
const selectedGroup = computed(() => {
  // 未勾选设备、默认作用于当前分组时，定时任务目标直接为该分组
  if (groupScope.value) return groupScope.value
  if (typeof groupFilter.value !== 'number') return null
  const g = groups.byId(groupFilter.value)
  if (!g) return null
  const members = devices.list.filter((d) => d.uid && g.uids.includes(d.uid)).map((d) => d.uid!)
  const sel = new Set(selectedUids.value)
  return members.length && members.length === sel.size && members.every((u) => sel.has(u)) ? g : null
})
/** 正在新建的批量定时任务 */
const batchTask = ref<Task | null>(null)
function openBatchTask() {
  const g = selectedGroup.value
  batchTask.value = newTask({
    cron: '0 9 * * *',
    targets: g ? { all: false, uids: [], groupIds: [g.id] } : { all: false, uids: [...selectedUids.value], groupIds: [] },
  })
}

/** 分组按 uid 记录，离线的已知设备也可设置分组 */
const selectedUids = computed(() =>
  [...new Set(devices.list.filter((d) => selected.value.has(d.key) && d.uid).map((d) => d.uid!))],
)

/**
 * 操作范围：勾选了设备时只作用于所选设备；处于某个分组且未勾选任何设备时，默认作用于整个分组。
 * 分组范围按分组成员计算，不受搜索词、在线 / 离线筛选影响；「全部」「未分组」下仍需手动勾选，避免误操作全部设备。
 */
const currentGroup = computed(() => (typeof groupFilter.value === 'number' ? groups.byId(groupFilter.value) ?? null : null))
const groupScope = computed(() => (!selected.value.size ? currentGroup.value : null))
/** 批量操作实际作用的在线设备 */
const targetSerials = computed(() => {
  const g = groupScope.value
  if (!g) return selectedSerials.value
  return devices.list.filter((d) => d.uid && g.uids.includes(d.uid) && d.state === 'device' && d.serial).map((d) => d.serial!)
})
/** 操作范围说明：用于工具栏状态与弹窗标题 */
const scopeText = computed(() =>
  groupScope.value ? `分组「${groupScope.value.name}」在线 ${targetSerials.value.length} 台` : `${targetSerials.value.length} 台`,
)

// 切换分组时清空勾选：避免在 A 组勾选的设备在切到 B 组后仍作为操作目标，切换后默认作用于新分组
watch(groupFilter, () => (selected.value = new Set()))

// 删除分组后若正处于该分组筛选，回到全部
watch(
  () => groups.list.map((g) => g.id).join(','),
  () => {
    if (typeof groupFilter.value === 'number' && !groups.byId(groupFilter.value)) groupFilter.value = 'all'
  },
)

function toggle(d: DeviceView) {
  const s = new Set(selected.value)
  s.has(d.key) ? s.delete(d.key) : s.add(d.key)
  selected.value = s
}
function selectAll() {
  const all = shown.value.every((d) => selected.value.has(d.key))
  selected.value = all ? new Set() : new Set(shown.value.map((d) => d.key))
}

// ---------- 单设备操作 ----------
async function openControl(d: DeviceView) {
  const serial = d.serial!
  const label = `control-${serial.replace(/[^a-zA-Z0-9_-]/g, '_')}`
  const existing = await WebviewWindow.getByLabel(label)
  if (existing) {
    await existing.setFocus()
    return
  }
  const w = new WebviewWindow(label, {
    url: `index.html#/control/${encodeURIComponent(serial)}`,
    title: `操控 - ${deviceName(d)}`,
    width: 480,
    height: 920,
    // 横屏流会把窗口调成矮宽形，最小高度不能按竖屏设定
    minWidth: 320,
    minHeight: 240,
  })
  w.once('tauri://error', (e) => toast.err(`无法打开操控窗口: ${JSON.stringify(e.payload)}`))
}

async function remove(d: DeviceView) {
  const tip =
    d.transport === 'usb' && d.state === 'device'
      ? '将删除该设备的备注记录。USB 设备仍连接时会立即重新出现。继续？'
      : '将断开连接并删除该设备的备注记录，继续？'
  // 文案与卡片菜单「移除记录」一致：只移除本机记录与连接，不影响设备上的数据
  if (!(await ask(tip, { title: '移除设备记录', kind: 'warning' }))) return
  // if (!(await ask(tip, { title: '删除设备', kind: 'warning' }))) return
  try {
    await api.removeDevice(d.serial, d.uid)
    toast.ok('已移除')
    // toast.ok('已删除')
  } catch (e) {
    toast.err(e)
  }
}

async function shutdown(d: DeviceView) {
  if (!(await ask(`确定关机「${deviceName(d)}」？`, { title: '关机', kind: 'warning' }))) return
  try {
    await api.shutdownDevice(d.serial!)
    toast.ok('已发送关机指令')
  } catch (e) {
    toast.err(e)
  }
}

async function reboot(d: DeviceView) {
  if (!(await ask(`确定重启「${deviceName(d)}」？`, { title: '重启', kind: 'warning' }))) return
  try {
    await api.rebootDevice(d.serial!)
    toast.ok('已发送重启指令，设备重新上线后会自动出现在列表中')
  } catch (e) {
    toast.err(e)
  }
}

/** 设备定时任务弹窗（定时重启 / 定时执行） */
const scheduleTarget = ref<DeviceView | null>(null)

async function snapshot(d: DeviceView) {
  try {
    const path = await api.saveScreenshot(d.serial!)
    // 保存时后端同步刷新了缩略图，直接复用 thumb 协议展示预览
    toast.shot(path, thumbUrl(d.serial!, Date.now()))
  } catch (e) {
    toast.err(e)
  }
}

async function wireless(d: DeviceView) {
  try {
    toast.info('正在切换为无线调试…')
    const addr = await api.enableWireless(d.serial!)
    toast.ok(`已通过 ${addr} 连接，可拔掉 USB`)
  } catch (e) {
    toast.err(e)
  }
}

// ---------- 备注 ----------
const noteTarget = ref<DeviceView | null>(null)
const noteAlias = ref('')
const noteText = ref('')
function editNote(d: DeviceView) {
  noteTarget.value = d
  noteAlias.value = d.alias
  noteText.value = d.note
}
async function saveNote() {
  const d = noteTarget.value!
  try {
    await api.setDeviceNote(d.uid!, noteAlias.value, noteText.value)
    noteTarget.value = null
  } catch (e) {
    toast.err(e)
  }
}

// ---------- 连接 ----------
const showConnect = ref(false)
const connectAddr = ref('')
/** 连接失败后的配对回退：配对成功后由弹窗自动重连该地址 */
const pairFallback = ref<{ host: string; connectAddr: string } | null>(null)

async function connect() {
  const raw = connectAddr.value.trim()
  const addr = raw.includes(':') ? raw : `${raw}:5555`
  try {
    toast.ok(await api.connectDevice(addr))
    showConnect.value = false
    connectAddr.value = ''
  } catch (e) {
    // 5555 是 adb tcpip 方式，无需配对；其他端口为 Android 11+ 无线调试，失败多为未配对，回退到配对码
    const [host, port] = [addr.slice(0, addr.lastIndexOf(':')), addr.slice(addr.lastIndexOf(':') + 1)]
    if (port !== '5555') {
      showConnect.value = false
      pairFallback.value = { host, connectAddr: addr }
    } else toast.err(e)
  }
}

// ---------- 批量 ----------
type BatchKind = 'shell' | 'launchApp' | 'stopApp' | 'reboot' | 'shutdown'
const batchKind = ref<BatchKind | null>(null)
const batchParam = ref('')
/** 批量启动应用时的入口 Activity，可选 */
const batchActivity = ref('')
// 每次打开批量弹窗时清空上次填写的参数
watch(
  () => batchKind.value,
  (k) => {
    if (k) {
      batchParam.value = ''
      batchActivity.value = ''
    }
  },
)
/**
 * 「执行命令」：选择一个动作（与任务步骤相同的行为目录，默认 shell）填写参数后，立即在所选设备上执行。
 * 不涉及定时任务；参数编辑复用 TaskStepEditor 的独立模式。上次填写的动作与参数在本次会话内保留。
 */
const cmdStep = ref<TaskStep>(newStep(defaultAction('shell')))
const cmdGroups = computed(() => {
  const m = new Map<ActionGroup, typeof ACTION_TYPES>()
  for (const a of ACTION_TYPES) m.set(a.group, [...(m.get(a.group) ?? []), a])
  return [...m.entries()]
})
function setCmdType(type: TaskAction['type']) {
  cmdStep.value = newStep(defaultAction(type))
}
/** 必填参数是否已填写（详细合法性由后端 validate 校验） */
const cmdReady = computed(() => {
  const a = cmdStep.value.action
  switch (a.type) {
    case 'shell':
      return !!a.command.trim()
    case 'launchApp':
    case 'stopApp':
      return !!a.package.trim()
    case 'installApk':
      return !!a.path.trim()
    case 'inputText':
      return !!a.text
    default:
      return true
  }
})
async function runCmd() {
  batchBusy.value = true
  try {
    batchResults.value = await api.batchRun(targetSerials.value, cmdStep.value.action)
    batchKind.value = null
  } catch (e) {
    toast.err(e)
  } finally {
    batchBusy.value = false
  }
}

const batchBusy = ref(false)
const batchResults = ref<BatchResult[] | null>(null)
const showBackup = ref(false)

const batchTitle: Record<BatchKind, string> = {
  shell: '批量执行命令',
  launchApp: '批量启动应用',
  stopApp: '批量停止应用',
  reboot: '批量重启',
  shutdown: '批量关机',
}

async function runBatch() {
  const kind = batchKind.value!
  let action: TaskAction
  switch (kind) {
    case 'shell':
      action = { type: 'shell', command: batchParam.value }
      break
    case 'launchApp':
      action = { type: 'launchApp', package: batchParam.value.trim(), activity: batchActivity.value.trim() || undefined }
      break
    case 'stopApp':
      action = { type: 'stopApp', package: batchParam.value.trim() }
      break
    default:
      action = { type: kind }
  }
  batchBusy.value = true
  try {
    batchResults.value = await api.batchRun(targetSerials.value, action)
    batchKind.value = null
  } catch (e) {
    toast.err(e)
  } finally {
    batchBusy.value = false
  }
}

async function batchInstall() {
  const file = await open({ title: '选择 APK', filters: [{ name: 'APK', extensions: ['apk'] }] })
  if (typeof file !== 'string') return
  toast.info(`正在向 ${scopeText.value}设备安装…`)
  try {
    batchResults.value = await api.installApk(targetSerials.value, file)
  } catch (e) {
    toast.err(e)
  }
}

function serialName(serial: string) {
  const d = devices.bySerial(serial)
  return d ? deviceName(d) : serial
}

/** 批量结果中的地址列：mDNS 连接显示 ip:port */
function serialAddress(serial: string) {
  const d = devices.bySerial(serial)
  return d ? deviceAddress(d) : serial
}
</script>

<template>
  <PageHeader title="设备" :sub="`共 ${devices.stats.total} 台，在线 ${devices.stats.online} 台`">
    <input v-model="keyword" class="input !w-56" placeholder="搜索名称 / 序列号 / 备注" />
    <select v-model="filter" class="input !w-24">
      <option value="all">全部</option>
      <option value="online">在线</option>
      <option value="offline">离线</option>
    </select>
    <button class="btn-primary" @click="showConnect = true">连接设备</button>
  </PageHeader>

  <!-- 分组筛选：点分组后「全选」即选中整组，再用下方批量操作 -->
  <div class="flex flex-wrap items-center gap-1.5 border-b border-zinc-800 px-6 py-2 text-xs">
    <span class="mr-1 text-zinc-500">分组</span>
    <button
      class="rounded-full px-2.5 py-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
      :class="{ '!bg-zinc-800 !text-zinc-50': groupFilter === 'all' }"
      @click="groupFilter = 'all'"
    >
      全部 {{ devices.list.length }}
    </button>
    <button
      v-for="g in groups.list"
      :key="g.id"
      class="flex items-center gap-1.5 rounded-full px-2.5 py-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
      :class="{ '!bg-zinc-800 !text-zinc-50': groupFilter === g.id }"
      @click="groupFilter = g.id"
    >
      <span class="h-2 w-2 rounded-full" :class="groupColor(g.color).dot" />{{ g.name }} {{ groupCount(g.id) }}
    </button>
    <button
      v-if="groups.list.length"
      class="rounded-full px-2.5 py-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
      :class="{ '!bg-zinc-800 !text-zinc-50': groupFilter === 'none' }"
      @click="groupFilter = 'none'"
    >
      未分组 {{ ungroupedCount }}
    </button>
    <button class="ml-1 rounded px-2 py-1 text-emerald-400 hover:bg-zinc-800" @click="showGroupManager = true">
      管理分组
    </button>
  </div>

  <!-- 批量操作栏 -->
  <div class="flex flex-wrap items-center gap-2 border-b border-zinc-800 px-6 py-2.5 text-sm">
    <button class="btn-ghost !py-1" @click="selectAll">全选 / 取消</button>
    <span v-if="groupScope" class="text-xs text-zinc-500" title="未勾选设备时，右侧操作作用于整个分组；勾选设备后只作用于所选设备">
      当前分组「{{ groupScope.name }}」在线 {{ targetSerials.length }} 台
    </span>
    <span v-else class="text-xs text-zinc-500">已选在线设备 {{ selectedSerials.length }} 台</span>
    <button class="btn-ghost !py-1" :disabled="!selectedUids.length" @click="showGroupAssign = true">
      设置分组{{ selectedUids.length ? `（${selectedUids.length}）` : '' }}
    </button>

    <div class="ml-auto flex flex-wrap items-center gap-2">
      <!--
        定时任务与右侧「立即操作」同属对所选设备的操作，放在操作区最前，用分隔线区分「定时 / 立即」。
        目标（分组或所选设备）不写进按钮文案，避免与左侧选择状态重复，改在悬停提示和编辑器目标区展示。
      -->
      <button
        class="btn-ghost !py-1"
        :disabled="!selectedUids.length && !groupScope"
        :title="
          !selectedUids.length && !groupScope
            ? '先选择设备'
            : selectedGroup
              ? `为分组「${selectedGroup.name}」新建定时任务，之后加入该分组的设备也会执行`
              : `为所选 ${selectedUids.length} 台设备新建定时任务`
        "
        @click="openBatchTask"
      >
        定时任务
      </button>
      <span class="h-5 w-px bg-zinc-800" aria-hidden="true" />
      <!-- 按危险程度配色：灰 无副作用 / 琥珀 改变状态 / 浅红 中断运行 / 实心红 需人工恢复 -->
      <button class="btn-caution !py-1" :disabled="!targetSerials.length" @click="batchKind = 'shell'">执行命令</button>
      <button class="btn-ghost !py-1" :disabled="!targetSerials.length" @click="batchKind = 'launchApp'">
        启动应用
      </button>
      <button class="btn-caution !py-1" :disabled="!targetSerials.length" @click="batchKind = 'stopApp'">
        停止应用
      </button>
      <button class="btn-caution !py-1" :disabled="!targetSerials.length" @click="batchInstall">安装 APK</button>
      <button class="btn-ghost !py-1" :disabled="!targetSerials.length" @click="showBackup = true">备份</button>
      <button class="btn-risk !py-1" :disabled="!targetSerials.length" @click="batchKind = 'reboot'">重启</button>
      <button class="btn-danger !py-1" :disabled="!targetSerials.length" @click="batchKind = 'shutdown'">关机</button>
    </div>
  </div>

  <BackupPanel />

  <div v-if="!devices.list.length" class="p-16 text-center text-sm text-zinc-500">
    暂无设备。用 USB 连接手机并开启调试，或点击「连接设备」通过 IP 连接，也可在「设备发现」中查找。
  </div>
  <!-- 卡片区域单独滚动，分组栏与批量操作栏固定在上方；行高按内容（卡片 overflow-hidden，否则会被压扁） -->
  <div
    class="grid min-h-0 flex-1 content-start gap-4 overflow-auto p-6"
    style="grid-template-columns: repeat(auto-fill, minmax(170px, 1fr)); grid-auto-rows: max-content"
  >
    <DeviceCard
      v-for="d in shown"
      :key="d.key"
      :device="d"
      :thumb-ts="d.serial ? devices.thumbs[d.serial] : undefined"
      :selected="selected.has(d.key)"
      :groups="groups.groupsOf(d.uid)"
      @toggle="toggle(d)"
      @remove="remove(d)"
      @shutdown="shutdown(d)"
      @reboot="reboot(d)"
      @schedule="scheduleTarget = d"
      @control="openControl(d)"
      @files="openIn('/files', d)"
      @apps="openIn('/apps', d)"
      @note="editNote(d)"
      @snapshot="snapshot(d)"
      @wireless="wireless(d)"
    />
  </div>

  <Modal v-if="noteTarget" title="设备备注" @close="noteTarget = null">
    <div class="space-y-3">
      <div class="text-xs text-zinc-500">
        硬件序列号 <span class="font-mono">{{ noteTarget.uid }}</span
        >，重新连接（USB 或 WiFi）后自动显示。
      </div>
      <div>
        <span class="label">别名</span>
        <input v-model="noteAlias" class="input" :placeholder="noteTarget.model" />
      </div>
      <div>
        <span class="label">备注</span>
        <textarea v-model="noteText" rows="4" class="input" placeholder="如：机架 A-03，测试账号 xxx" />
      </div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="noteTarget = null">取消</button>
      <button class="btn-primary" @click="saveNote">保存</button>
    </template>
  </Modal>

  <Modal v-if="showConnect" title="通过 IP 连接" @close="showConnect = false">
    <span class="label">地址（端口默认 5555；Android 11+ 无线调试请填页面上显示的端口）</span>
    <input v-model="connectAddr" class="input font-mono" placeholder="192.168.1.20:5555" @keyup.enter="connect" />
    <p class="mt-2 text-xs text-zinc-500">
      Android 11+ 无线调试填手机「无线调试」页显示的 IP:端口；首次连接失败时会引导你输入配对码。
    </p>
    <template #footer>
      <button class="btn-ghost" @click="showConnect = false">取消</button>
      <button class="btn-primary" :disabled="!connectAddr.trim()" @click="connect">连接</button>
    </template>
  </Modal>

  <Modal
    v-if="batchKind"
    :title="`${batchTitle[batchKind]}（${scopeText}）`"
    :width="batchKind === 'shell' ? '640px' : undefined"
    @close="batchKind = null"
  >
    <template v-if="batchKind === 'shell'">
      <span class="label">动作</span>
      <select
        class="input"
        :value="cmdStep.action.type"
        @change="setCmdType(($event.target as HTMLSelectElement).value as TaskAction['type'])"
      >
        <optgroup v-for="[g, items] in cmdGroups" :key="g" :label="g">
          <option v-for="a in items" :key="a.value" :value="a.value">{{ a.label }}（{{ a.hint }}）</option>
        </optgroup>
      </select>
      <span class="label mt-3">参数</span>
      <TaskStepEditor v-model:step="cmdStep" :index="0" :total="1" :serials="targetSerials" standalone />
    </template>
    <!-- 历史实现：仅支持输入 shell 命令（已由上方「选择动作 + 参数」取代，shell 仍为默认动作）
    <template v-if="batchKind === 'shell'">
      <span class="label">shell 命令</span>
      <textarea v-model="batchParam" rows="3" class="input font-mono" placeholder="settings put system screen_brightness 100" />
    </template>
    -->
    <template v-else-if="batchKind === 'launchApp' || batchKind === 'stopApp'">
      <span class="label">包名</span>
      <!-- 从选中设备的已安装应用中筛选，也可手填 -->
      <div class="flex"><AppInput v-model="batchParam" :serials="targetSerials" /></div>
      <template v-if="batchKind === 'launchApp'">
        <span class="label mt-3">入口 Activity</span>
        <div class="flex"><ActivityInput v-model="batchActivity" :package="batchParam" :serials="targetSerials" /></div>
      </template>
    </template>
    <p v-else class="text-sm text-zinc-300">
      确认对{{ groupScope ? `分组「${groupScope.name}」的 ${targetSerials.length} 台在线设备` : `选中的 ${targetSerials.length} 台设备` }}执行该操作？
    </p>
    <template #footer>
      <button class="btn-ghost" @click="batchKind = null">取消</button>
      <button v-if="batchKind === 'shell'" class="btn-primary" :disabled="batchBusy || !cmdReady" @click="runCmd">
        {{ batchBusy ? '执行中…' : '执行' }}
      </button>
      <button
        v-else
        class="btn-primary"
        :disabled="
          batchBusy ||
          ((batchKind === 'launchApp' || batchKind === 'stopApp') && !batchParam.trim())
        "
        @click="runBatch"
      >
        {{ batchBusy ? '执行中…' : '执行' }}
      </button>
    </template>
  </Modal>

  <Modal v-if="batchResults" title="执行结果" width="720px" @close="batchResults = null">
    <div class="mb-2 text-sm text-zinc-400">
      成功 {{ batchResults.filter((r) => r.ok).length }} / 失败 {{ batchResults.filter((r) => !r.ok).length }}
    </div>
    <div class="max-h-[60vh] divide-y divide-zinc-800 overflow-auto rounded border border-zinc-800">
      <div v-for="r in batchResults" :key="r.serial" class="px-3 py-2">
        <div class="flex items-center gap-2 text-sm">
          <span class="badge" :class="r.ok ? 'bg-emerald-900 text-emerald-300' : 'bg-rose-900 text-rose-300'">
            {{ r.ok ? 'OK' : 'ERR' }}
          </span>
          <span class="text-zinc-200">{{ serialName(r.serial) }}</span>
          <span class="font-mono text-xs text-zinc-500">{{ serialAddress(r.serial) }}</span>
        </div>
        <pre v-if="r.output.trim()" class="mt-1 max-h-32 overflow-auto text-xs whitespace-pre-wrap text-zinc-400">{{
          r.output
        }}</pre>
      </div>
    </div>
  </Modal>

  <BackupDialog v-if="showBackup" :serials="targetSerials" @close="showBackup = false" />

  <GroupManager v-if="showGroupManager" @close="showGroupManager = false" />
  <GroupAssign v-if="showGroupAssign" :uids="selectedUids" @close="showGroupAssign = false" />
  <DeviceSchedule v-if="scheduleTarget" :device="scheduleTarget" @close="scheduleTarget = null" />
  <TaskEditor v-if="batchTask" :task="batchTask" @close="batchTask = null" />
  <PairDialog
    v-if="pairFallback"
    :host="pairFallback.host"
    :connect-addr="pairFallback.connectAddr"
    @close="pairFallback = null"
  />
</template>
