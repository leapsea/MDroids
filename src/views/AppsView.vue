<script setup lang="ts">
/**
 * 应用管理（多设备）：合并所选设备的应用列表，按包名展示覆盖台数。
 * 启动 / 停止 / 卸载作用于已安装该应用的设备；安装 APK 作用于全部所选设备；
 * 导出取第一台安装了该应用的设备（同一包名的 APK 内容一致）。
 * 系统应用可冻结 / 解冻（pm disable-user / pm enable），后端拒绝冻结系统核心组件。
 */
import { computed, ref, watch } from 'vue'
import { ask, open } from '@tauri-apps/plugin-dialog'
import PageHeader from '../components/PageHeader.vue'
import DeviceBar from '../components/DeviceBar.vue'
import TableHead from '../components/TableHead.vue'
import ProgressButton from '../components/ProgressButton.vue'
import { api, type AppInfo, type TaskAction } from '../api'
import { useDevices } from '../stores/devices'
import { useDeviceSelection } from '../stores/selection'
import { useToast } from '../stores/toast'
import { useAppExports } from '../stores/appExports'
import { runBatch, summarize } from '../lib/batch'
import { useTable, type Column } from '../composables/useTable'

interface AppRow extends AppInfo {
  /** 已安装该应用的设备 */
  serials: string[]
  /** 其中已冻结的设备 */
  frozen: string[]
}

const devices = useDevices()
const sel = useDeviceSelection()
const toast = useToast()
const appExports = useAppExports()

const rows = ref<AppRow[]>([])
const includeSystem = ref(false)
const keyword = ref('')
const loading = ref(false)
const busyPkg = ref<string | null>(null)
/** 该应用有操作或导出正在进行，行内按钮全部禁用 */
const rowBusy = (a: AppRow) => busyPkg.value === a.package || appExports.isRunning(a.package)

const multi = computed(() => sel.active.length > 1)
const shown = computed(() => {
  const k = keyword.value.trim().toLowerCase()
  return k ? rows.value.filter((a) => a.package.toLowerCase().includes(k)) : rows.value
})

// 「覆盖」列只在多设备时出现
const table = useTable<AppRow>('apps', shown, () => {
  const cols: Column<AppRow>[] = [
    { key: 'package', label: '包名', width: 280, flex: true, sort: (a) => a.package },
    { key: 'path', label: '安装路径', width: 320, sort: (a) => a.apkPath },
    // 类型列同时展示冻结状态：用户 < 系统 < 已冻结
    { key: 'type', label: '类型', width: 120, sort: (a) => (a.system ? 1 : 0) + (a.frozen.length ? 2 : 0) },
    // 操作列按按钮实际所需宽度固定（系统应用 5 个按钮约 224px + 内边距），不随窗口缩放，避免按钮被裁掉
    { key: 'ops', label: '操作', width: 256, align: 'right', fixed: true },
  ]
  if (multi.value) cols.splice(3, 0, { key: 'cover', label: '覆盖', width: 80, sort: (a) => a.serials.length })
  return cols
})

function report(label: string, results: { serial: string; ok: boolean; error?: string; output?: string }[]) {
  const r = summarize(label, results, sel.nameOf)
  r.ok ? toast.ok(r.text) : toast.err(r.text)
}

async function load() {
  const targets = [...sel.active]
  if (!targets.length) {
    rows.value = []
    return
  }
  loading.value = true
  try {
    const results = await runBatch(targets, (s) => api.listApps(s, includeSystem.value))
    const map = new Map<string, AppRow>()
    for (const r of results) {
      for (const a of r.value ?? []) {
        const row = map.get(a.package) ?? { ...a, serials: [], frozen: [] }
        row.serials.push(r.serial)
        if (a.disabled) row.frozen.push(r.serial)
        map.set(a.package, row)
      }
    }
    rows.value = [...map.values()].sort((a, b) => a.package.localeCompare(b.package))
    if (results.some((r) => !r.ok)) report('读取应用列表', results)
  } finally {
    loading.value = false
  }
}

/** 在已安装该应用的设备上批量执行启动 / 停止 */
async function runAction(a: AppRow, type: 'launchApp' | 'stopApp') {
  busyPkg.value = a.package
  try {
    const action: TaskAction = { type, package: a.package }
    report(type === 'launchApp' ? '启动' : '停止', await api.batchRun(a.serials, action))
  } catch (e) {
    toast.err(e)
  } finally {
    busyPkg.value = null
  }
}

async function uninstall(a: AppRow) {
  const scope = a.serials.length > 1 ? `在 ${a.serials.length} 台设备上` : ''
  if (!(await ask(`${scope}卸载 ${a.package}？`, { title: '卸载应用', kind: 'warning' }))) return
  busyPkg.value = a.package
  try {
    const results = await runBatch(a.serials, (s) => api.uninstallApp(s, a.package))
    report('卸载', results)
    const removed = new Set(results.filter((r) => r.ok).map((r) => r.serial))
    a.serials = a.serials.filter((s) => !removed.has(s))
    rows.value = rows.value.filter((r) => r.serials.length)
  } finally {
    busyPkg.value = null
  }
}

/** 全部设备都已冻结时为解冻，否则冻结尚未冻结的设备 */
const allFrozen = (a: AppRow) => a.frozen.length === a.serials.length

async function toggleFreeze(a: AppRow) {
  const unfreeze = allFrozen(a)
  const targets = unfreeze ? a.serials : a.serials.filter((s) => !a.frozen.includes(s))
  if (!unfreeze) {
    const scope = targets.length > 1 ? `在 ${targets.length} 台设备上` : ''
    const msg = `${scope}冻结 ${a.package}？\n冻结后应用无法启动、图标隐藏，数据保留，可随时解冻。冻结错误的系统组件可能导致相关功能异常。`
    if (!(await ask(msg, { title: '冻结应用', kind: 'warning' }))) return
  }
  busyPkg.value = a.package
  try {
    const results = await runBatch(targets, (s) => (unfreeze ? api.unfreezeApp(s, a.package) : api.freezeApp(s, a.package)))
    report(unfreeze ? '解冻' : '冻结', results)
    const done = results.filter((r) => r.ok).map((r) => r.serial)
    a.frozen = unfreeze ? a.frozen.filter((s) => !done.includes(s)) : [...a.frozen, ...done]
  } finally {
    busyPkg.value = null
  }
}

async function exportApk(a: AppRow) {
  const dir = await open({ directory: true, title: '选择导出目录' })
  if (typeof dir !== 'string') return
  await appExports.run(a.serials[0], a.package, dir)
  /* 旧逻辑：只禁用按钮，没有进度；状态已移到 stores/appExports
  busyPkg.value = a.package
  try {
    const files = await api.exportApp(a.serials[0], a.package, dir)
    toast.ok(`已导出 ${files.length} 个文件到 ${dir}`)
  } catch (e) {
    toast.err(e)
  } finally {
    busyPkg.value = null
  }
  */
}

async function install() {
  const file = await open({ title: '选择 APK', filters: [{ name: 'APK', extensions: ['apk'] }] })
  if (typeof file !== 'string') return
  toast.info(`正在安装到 ${sel.active.length} 台设备…`)
  try {
    report('安装', await api.installApk([...sel.active], file))
    load()
  } catch (e) {
    toast.err(e)
  }
}

// 设备列表加载完成后补默认设备；所选设备或筛选条件变化时重新读取
watch(() => devices.online.length, sel.ensureDefault, { immediate: true })
watch([() => sel.active.join(','), includeSystem], load, { immediate: true })
</script>

<template>
  <PageHeader title="应用管理" :sub="sel.active.length ? `${sel.active.length} 台设备` : '请选择设备'">
    <input v-model="keyword" class="input !w-56" placeholder="搜索包名" />
    <label class="flex items-center gap-1.5 text-sm text-zinc-400">
      <input v-model="includeSystem" type="checkbox" class="accent-emerald-500" />系统应用
    </label>
    <button class="btn-ghost" :disabled="loading || !sel.active.length" @click="load">刷新</button>
    <button class="btn-primary" :disabled="!sel.active.length" @click="install">
      安装 APK{{ multi ? `（${sel.active.length} 台）` : '' }}
    </button>
  </PageHeader>

  <DeviceBar />

  <div class="flex min-h-0 flex-1 flex-col p-6">
    <div v-if="!sel.active.length" class="py-16 text-center text-sm text-zinc-500">
      请在上方「选择设备…」中选择要管理的在线设备
    </div>
    <template v-else>
      <div class="card min-h-0 overflow-auto">
        <table class="grid-table" :style="table.style">
          <TableHead :table="table" />
          <tbody>
            <tr v-if="loading">
              <td :colspan="multi ? 5 : 4" class="py-10 text-center text-zinc-500">加载中…</td>
            </tr>
            <tr v-for="a in table.sorted" v-else :key="a.package">
              <td class="truncate font-mono text-zinc-100" :title="a.package"><span>{{ a.package }}</span></td>
              <td class="truncate font-mono text-xs text-zinc-500" :title="a.apkPath"><span>{{ a.apkPath }}</span></td>
              <td>
                <span class="badge" :class="a.system ? 'bg-zinc-800 text-zinc-400' : 'bg-sky-900 text-sky-300'">
                  {{ a.system ? '系统' : '用户' }}
                </span>
                <span
                  v-if="a.frozen.length"
                  class="badge ml-1 bg-amber-900 text-amber-300"
                  :title="a.frozen.map(sel.nameOf).join('\n')"
                  >已冻结{{ multi ? ` ${a.frozen.length}/${a.serials.length}` : '' }}</span
                >
              </td>
              <td v-if="multi" class="text-xs" :title="a.serials.map(sel.nameOf).join('\n')">
                <span :class="a.serials.length === sel.active.length ? 'text-zinc-400' : 'text-amber-300'">
                  {{ a.serials.length }} / {{ sel.active.length }}
                </span>
              </td>
              <td class="text-right">
                <div class="flex justify-end gap-1.5">
                  <button
                    class="btn-ghost !px-2 !py-1 text-xs"
                    :disabled="rowBusy(a)"
                    @click="runAction(a, 'launchApp')"
                  >
                    启动
                  </button>
                  <button
                    class="btn-ghost !px-2 !py-1 text-xs"
                    :disabled="rowBusy(a)"
                    @click="runAction(a, 'stopApp')"
                  >
                    停止
                  </button>
                  <button
                    v-if="a.system"
                    class="btn-ghost !px-2 !py-1 text-xs"
                    :class="{ '!text-amber-300': !allFrozen(a) }"
                    :disabled="rowBusy(a)"
                    @click="toggleFreeze(a)"
                  >
                    {{ allFrozen(a) ? '解冻' : '冻结' }}
                  </button>
                  <ProgressButton
                    class="btn-ghost !px-2 !py-1 text-xs"
                    :loading="appExports.isRunning(a.package)"
                    :progress="appExports.items[a.package]?.progress ?? null"
                    :done="appExports.items[a.package]?.status === 'done'"
                    :disabled="rowBusy(a)"
                    @click="exportApk(a)"
                  >
                    导出
                  </ProgressButton>
                  <button class="btn-danger !px-2 !py-1 text-xs" :disabled="rowBusy(a)" @click="uninstall(a)">
                    卸载
                  </button>
                </div>
              </td>
            </tr>
            <tr v-if="!loading && !shown.length">
              <td :colspan="multi ? 5 : 4" class="py-10 text-center text-zinc-500">无应用</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p class="mt-2 text-xs text-zinc-500">
        共 {{ rows.length }} 个应用<template v-if="multi">；「覆盖」为已安装该应用的设备数，操作只作用于这些设备</template>
      </p>
    </template>
  </div>
</template>
