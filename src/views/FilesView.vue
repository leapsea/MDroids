<script setup lang="ts">
/**
 * 文件管理（多设备）：以「浏览设备」的目录结构为准导航，
 * 上传 / 新建文件夹 / 重命名 / 删除 / 下载 / 备份作用于全部所选设备的同一路径。
 * 多台下载时按设备分子目录保存，避免同名文件互相覆盖。
 * 下载以「设备 × 条目」为单位创建任务交给下载中心，触发后圆点飞入右上角图标，进度在下载中心查看。
 * 可按类型（图片 / 视频 / 音频等）筛选文件，目录始终保留以便继续浏览；勾选框支持 Shift 范围选择。
 */
import { computed, nextTick, ref, watch } from 'vue'
import { ask, open } from '@tauri-apps/plugin-dialog'
import PageHeader from '../components/PageHeader.vue'
import ProgressButton from '../components/ProgressButton.vue'
import DeviceBar from '../components/DeviceBar.vue'
import Modal from '../components/Modal.vue'
import ContextMenu, { type MenuItem } from '../components/ContextMenu.vue'
import BackupDialog from '../components/BackupDialog.vue'
import BackupPanel from '../components/BackupPanel.vue'
import TableHead from '../components/TableHead.vue'
import { api, errText, type DragEntry, type RemoteEntry } from '../api'
import { useDevices } from '../stores/devices'
import { useDeviceSelection } from '../stores/selection'
import { useToast } from '../stores/toast'
import { useDownloads } from '../stores/downloads'
import { useFlyToDownloads } from '../composables/useFlyToDownloads'
import { fmtBytes, fmtTime } from '../lib/format'
import { runBatch, summarize, type Outcome } from '../lib/batch'
import { QUICK_DIRS, crumbsOf, joinPath, parentPath } from '../lib/remotePath'
import { useTable } from '../composables/useTable'
import { useFileDrop } from '../composables/useFileDrop'
import { canDragOut, useDragOut } from '../composables/useDragOut'
import { useRangeSelect } from '../composables/useRangeSelect'
import { FILE_KINDS, fileKindOf, type FileKind } from '../lib/fileKind'

const devices = useDevices()
const sel = useDeviceSelection()
const toast = useToast()
const downloads = useDownloads()
const flyer = useFlyToDownloads()

const browseSerial = ref<string | null>(null)
const path = ref('/sdcard')
const entries = ref<RemoteEntry[]>([])
const loading = ref(false)
const checked = ref<Set<string>>(new Set())
const showMkdir = ref(false)
const mkdirName = ref('')
const showBackup = ref(false)

const multi = computed(() => sel.active.length > 1)

/** 类型筛选：null 为全部；切换目录时保留，便于在多个目录中查找同类文件 */
const kind = ref<FileKind | null>(null)
const kindLabel = computed(() => FILE_KINDS.find((k) => k.value === kind.value)?.label ?? '')
/** 筛选后的条目：目录始终保留（否则无法进入子目录继续查找） */
const shown = computed(() =>
  kind.value ? entries.value.filter((e) => e.isDir || fileKindOf(e.name) === kind.value) : entries.value,
)
/** 筛选后的文件数，用于提示 */
const shownFiles = computed(() => shown.value.filter((e) => !e.isDir).length)

// 目录始终排在文件前面，排序只在各自分组内进行
const table = useTable<RemoteEntry>(
  'files',
  shown,
  // 旧逻辑：不筛选，直接使用 entries
  [
    { key: 'check', label: '', width: 36, fixed: true },
    { key: 'name', label: '名称', width: 240, flex: true, sort: (e) => e.name },
    { key: 'size', label: '大小', width: 112, align: 'right', sort: (e) => (e.isDir ? null : e.size) },
    { key: 'mtime', label: '修改时间', width: 176, sort: (e) => e.mtime },
    { key: 'ops', label: '操作', width: 120, align: 'right', fixed: true },
  ],
  { pin: (e) => (e.isDir ? 0 : 1) },
)
const crumbs = computed(() => crumbsOf(path.value))

/** Shift 范围选择按当前显示顺序（排序、筛选后）计算 */
const range = useRangeSelect(
  checked,
  () => table.sorted.map((e) => e.name),
)

/** 切换筛选：取消勾选被隐藏的条目，避免对看不见的文件执行下载、删除 */
function setKind(k: FileKind | null) {
  kind.value = k
  const visible = new Set(shown.value.map((e) => e.name))
  checked.value = new Set([...checked.value].filter((n) => visible.has(n)))
  range.reset()
}

function full(name: string) {
  return joinPath(path.value, name)
}

function report(label: string, results: Outcome<unknown>[]) {
  const r = summarize(label, results, sel.nameOf)
  r.ok ? toast.ok(r.text) : toast.err(r.text)
}

async function load(p = path.value) {
  if (!browseSerial.value) {
    entries.value = []
    return
  }
  loading.value = true
  try {
    entries.value = await api.listDir(browseSerial.value, p)
    path.value = p
    checked.value = new Set()
    range.reset()
  } catch (e) {
    toast.err(e)
  } finally {
    loading.value = false
  }
}

function enter(e: RemoteEntry) {
  if (e.isDir) load(full(e.name))
}

function up() {
  load(parentPath(path.value))
}

/** 常用位置下拉：选中即跳转，随后复位为占位项 */
function jump(e: Event) {
  const el = e.target as HTMLSelectElement
  if (el.value) load(el.value)
  el.value = ''
}

/* 旧逻辑：只能逐项切换，已由 range.click 取代（支持 Shift 范围选择）
function toggle(name: string) {
  const s = new Set(checked.value)
  s.has(name) ? s.delete(name) : s.add(name)
  checked.value = s
}
*/

/** 多台下载的设备子文件夹名：<设备名>-<序列号>，去掉文件系统非法字符（按钮下载与拖出共用） */
function deviceFolder(serial: string) {
  return `${sel.nameOf(serial)}-${serial}`.replace(/[\\/:*?"<>|]/g, '_')
}

/** 多台下载的本地子目录 */
function deviceDir(root: string, serial: string) {
  const sep = root.includes('\\') ? '\\' : '/'
  return `${root}${sep}${deviceFolder(serial)}`
}

/** 每台设备内按顺序执行多项操作（同一设备并发 sync 会互相干扰），设备之间并发 */
async function eachDevice(label: string, items: string[], fn: (serial: string, item: string) => Promise<unknown>) {
  const results = await runBatch([...sel.active], async (s) => {
    for (const it of items) await fn(s, it)
  })
  report(label, results)
  return results
}

/**
 * 下载：选择目录后为每台设备的每个条目创建下载任务，圆点从触发按钮飞入下载中心。
 * 远端路径在创建时固定，下载期间切换目录不影响任务。
 * 同一设备内顺序执行；某项失败或被取消不影响同设备的后续条目，失败计入汇总提示。
 */
async function download(names: string[], ev?: MouseEvent) {
  // 选择目录的对话框弹出前记录按钮位置，作为飞入动画起点
  const from = (ev?.currentTarget as HTMLElement | null)?.getBoundingClientRect()
  const dir = await open({ directory: true, title: '保存到' })
  if (typeof dir !== 'string') return
  const serials = [...sel.active]
  const specs = serials.flatMap((s) =>
    names.map((n) => ({ serial: s, remote: full(n), localDir: multi.value ? deviceDir(dir, s) : dir })),
  )
  const ids = downloads.create(specs)
  flyer.fly(from, ids.length).then(() => downloads.land(ids))
  const results = await runBatch(serials, async (s) => {
    let firstError: unknown = null
    for (let i = 0; i < specs.length; i++) {
      if (specs[i].serial !== s) continue
      try {
        await downloads.run(ids[i])
      } catch (e) {
        // 用户主动取消不算失败
        if (errText(e) !== '已取消') firstError ??= e
      }
    }
    if (firstError) throw firstError
  })
  report(`下载 ${names.length} 项`, results)
}

/*
// 历史实现：无任务反馈的批量拉取，同设备遇错即停止后续条目；已由上方下载任务版本取代
async function download(names: string[]) {
  const dir = await open({ directory: true, title: '保存到' })
  if (typeof dir !== 'string') return
  await eachDevice(`下载 ${names.length} 项`, names, (s, n) =>
    api.pullPath(s, full(n), multi.value ? deviceDir(dir, s) : dir),
  )
}
*/

/**
 * 拖出到访达：拖动已勾选的项会带上全部勾选项，否则只拖当前项。
 * 单台设备时每项各自出现；多台设备时每台设备一个子文件夹。松手后由后端创建下载任务。
 */
const dragOut = useDragOut<RemoteEntry>(async (entry) => {
  const items = checked.value.has(entry.name) ? entries.value.filter((e) => checked.value.has(e.name)) : [entry]
  const list: DragEntry[] = multi.value
    ? sel.active.map((serial) => ({
        serial,
        remotes: items.map((e) => full(e.name)),
        isDir: true,
        folder: deviceFolder(serial),
      }))
    : sel.active.flatMap((serial) =>
        items.map((e) => ({ serial, remotes: [full(e.name)], isDir: e.isDir, folder: null })),
      )
  try {
    await api.startFileDrag(list)
  } catch (e) {
    toast.err(e)
  }
})

/** 上传进行中：按钮与拖放共用，避免对同一设备并发 sync */
const uploading = ref(false)
/** 整批上传的完成比例 0–1 */
const uploadProgress = ref(0)

/**
 * 上传本地文件到当前目录（按钮选择与拖放共用）；拖放可带入文件夹。
 * 目标目录在开始时固定，上传期间切换目录不影响落点；结束时仍停留在该目录才刷新列表。
 */
async function uploadPaths(list: string[], from?: DOMRect) {
  if (uploading.value || !list.length) return
  const dest = path.value
  uploading.value = true
  uploadProgress.value = 0
  // 每台设备的每个文件记一份进度，整批按拖入项数等权平均（前端拿不到本地文件大小）
  const jobs = sel.active.length * list.length
  const ratios = new Map<string, number>()
  let sum = 0
  const update = (key: string, ratio: number) => {
    sum += ratio - (ratios.get(key) ?? 0)
    ratios.set(key, ratio)
    uploadProgress.value = sum / jobs
  }
  const serials = [...sel.active]
  const specs = serials.flatMap((s) => list.map((f) => ({ serial: s, localPath: f, remoteDir: dest })))
  const ids = downloads.createUpload(specs)
  flyer.fly(from, ids.length).then(() => downloads.land(ids))
  try {
    // 与下载一致：同一设备顺序执行，某项失败或取消不影响后续项，首个错误计入汇总提示
    const results = await runBatch(serials, async (s) => {
      let firstError: unknown = null
      for (let i = 0; i < specs.length; i++) {
        if (specs[i].serial !== s) continue
        try {
          // 数据写完后还需等设备确认，确认前最多记 99%
          await downloads.run(ids[i], (p) => update(ids[i], p.total ? Math.min(p.bytes / p.total, 0.99) : 0))
        } catch (e) {
          firstError ??= e
        }
        update(ids[i], 1)
      }
      if (firstError) throw firstError
    })
    report(`上传 ${list.length} 项`, results)
  } finally {
    uploading.value = false
  }
  if (path.value === dest) load()
}

async function upload(ev?: MouseEvent) {
  // 对话框弹出前记录按钮位置，作为飞入动画起点
  const from = (ev?.currentTarget as HTMLElement | null)?.getBoundingClientRect()
  const files = await open({ multiple: true, title: '选择要上传的文件' })
  if (!files) return
  await uploadPaths(Array.isArray(files) ? files : [files], from)
}

/* 历史实现：仅支持按钮选择，目标目录在每个文件上传时才读取；已由 uploadPaths 取代
async function upload() {
  const files = await open({ multiple: true, title: '选择要上传的文件' })
  if (!files) return
  const list = Array.isArray(files) ? files : [files]
  await eachDevice(`上传 ${list.length} 个文件`, list, (s, f) => api.pushFile(s, f, path.value))
  load()
}
*/

// 拖入上传：未选择设备、目录加载中、有弹窗打开或正在上传时不接受投放
const { hovering: dropCount } = useFileDrop(
  () => !!browseSerial.value && !loading.value && !uploading.value && !showMkdir.value && !showBackup.value && !renaming.value,
  (paths) => uploadPaths(paths),
)

async function remove(names: string[]) {
  const scope = multi.value ? `在 ${sel.active.length} 台设备上` : ''
  if (!(await ask(`${scope}删除 ${names.length} 项？此操作不可恢复。`, { title: '删除', kind: 'warning' }))) return
  await eachDevice(`删除 ${names.length} 项`, names, (s, n) => api.deletePath(s, full(n)))
  load()
}

async function mkdir() {
  const name = mkdirName.value.trim()
  await eachDevice('新建文件夹', [name], (s) => api.makeDir(s, full(name)))
  showMkdir.value = false
  mkdirName.value = ''
  load()
}

/** 右键菜单位置与目标条目 */
const menu = ref<{ x: number; y: number; entry: RemoteEntry } | null>(null)

/** 右击已勾选项且勾选多项时，菜单作用于全部勾选项；否则只作用于当前项 */
const menuItems = computed<MenuItem[]>(() => {
  const e = menu.value?.entry
  if (!e) return []
  const names = checked.value.has(e.name) && checked.value.size > 1 ? [...checked.value] : [e.name]
  const single = names.length === 1
  const suffix = single ? '' : ` ${names.length} 项`
  return [
    ...(single && e.isDir ? [{ label: '打开', run: () => enter(e) }] : []),
    { label: '重命名…', disabled: !single, run: () => startRename(e) },
    { label: `下载${suffix}`, run: (ev: MouseEvent) => download(names, ev) },
    { label: `删除${suffix}`, danger: true, run: () => remove(names) },
  ]
})

function openMenu(ev: MouseEvent, entry: RemoteEntry) {
  menu.value = { x: ev.clientX, y: ev.clientY, entry }
}

/** 正在重命名的条目；dir 在打开弹窗时固定，避免期间切换目录改错对象 */
const renaming = ref<{ dir: string; name: string } | null>(null)
const newName = ref('')
const renameInput = ref<HTMLInputElement | null>(null)
const renameBusy = ref(false)
const canRename = computed(() => {
  const v = newName.value.trim()
  return !renameBusy.value && !!v && v !== renaming.value?.name && !v.includes('/') && v !== '.' && v !== '..'
})

async function startRename(e: RemoteEntry) {
  renaming.value = { dir: path.value, name: e.name }
  newName.value = e.name
  await nextTick()
  renameInput.value?.focus()
  // 文件默认只选中主名部分，保留扩展名
  const dot = e.isDir ? -1 : e.name.lastIndexOf('.')
  renameInput.value?.setSelectionRange(0, dot > 0 ? dot : e.name.length)
}

async function rename() {
  const target = renaming.value
  if (!target || !canRename.value) return
  renameBusy.value = true
  try {
    await eachDevice(`重命名「${target.name}」`, [target.name], (s, n) =>
      api.renamePath(s, joinPath(target.dir, n), newName.value.trim()),
    )
  } finally {
    renameBusy.value = false
  }
  renaming.value = null
  load()
}

const backupPaths = computed(() => (checked.value.size ? [...checked.value].map(full) : [path.value]))

// 浏览设备不在所选范围内时（首次进入 / 被移除 / 掉线）切换到第一台
watch(() => devices.online.length, sel.ensureDefault, { immediate: true })
watch(
  () => sel.active.join(','),
  () => {
    if (!browseSerial.value || !sel.active.includes(browseSerial.value)) {
      browseSerial.value = sel.active[0] ?? null
      load()
    }
  },
  { immediate: true },
)
</script>

<template>
  <PageHeader title="文件管理" :sub="sel.active.length ? `${sel.active.length} 台设备` : '请选择设备'">
    <ProgressButton
      class="btn-ghost"
      :loading="uploading"
      :progress="uploadProgress"
      :disabled="!browseSerial"
      title="也可以把文件直接拖入窗口上传"
      @click="upload"
    >
      上传
    </ProgressButton>
    <!-- 历史实现：仅以文字提示上传中，没有进度
    <button class="btn-ghost" :disabled="!browseSerial || uploading" title="也可以把文件直接拖入窗口上传" @click="upload">
      {{ uploading ? '上传中…' : '上传' }}
    </button>
    -->
    <button class="btn-ghost" :disabled="!browseSerial" @click="showMkdir = true">新建文件夹</button>
    <button class="btn-primary" :disabled="!browseSerial" @click="showBackup = true">
      备份{{ checked.size ? `选中 ${checked.size} 项` : '当前目录' }}
    </button>
  </PageHeader>

  <DeviceBar />
  <BackupPanel />

  <div v-if="!browseSerial" class="py-16 text-center text-sm text-zinc-500">
    请在上方「选择设备…」中选择要管理的在线设备
  </div>
  <div v-else class="flex min-h-0 flex-1 flex-col p-6">
    <div class="mb-3 flex items-center gap-2">
      <button class="btn-ghost !px-2" :disabled="path === '/'" @click="up">↑</button>
      <div class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto text-sm">
        <template v-for="(c, i) in crumbs" :key="c.path">
          <span v-if="i > 1" class="text-zinc-600">/</span>
          <button class="rounded px-1.5 py-0.5 text-zinc-300 hover:bg-zinc-800" @click="load(c.path)">
            {{ c.name }}
          </button>
        </template>
      </div>
      <select
        v-if="multi"
        v-model="browseSerial"
        class="input !w-44"
        title="按这台设备的目录结构浏览；操作作用于全部所选设备"
        @change="load()"
      >
        <option v-for="s in sel.active" :key="s" :value="s">浏览：{{ sel.nameOf(s) }}</option>
      </select>
      <select class="input !w-36" aria-label="常用位置" @change="jump">
        <option value="">常用位置…</option>
        <option v-for="q in QUICK_DIRS" :key="q.path" :value="q.path">{{ q.label }}</option>
      </select>
      <button class="btn-ghost" @click="load()">刷新</button>
    </div>

    <!-- 类型筛选：单选，再次点击当前项不变；目录始终显示 -->
    <div class="mb-3 flex flex-wrap items-center gap-2 text-sm">
      <div class="flex flex-wrap rounded-md bg-zinc-800/70 p-0.5" role="radiogroup" aria-label="文件类型">
        <button
          v-for="k in [{ value: null, label: '全部' }, ...FILE_KINDS]"
          :key="k.value ?? 'all'"
          type="button"
          role="radio"
          :aria-checked="kind === k.value"
          class="shrink-0 rounded px-2.5 py-1 text-xs whitespace-nowrap text-zinc-400 transition-colors hover:text-zinc-100 focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none active:opacity-80 disabled:cursor-not-allowed disabled:opacity-40"
          :class="{ '!bg-zinc-950 !text-zinc-50 shadow-sm': kind === k.value }"
          :disabled="loading"
          @click="setKind(k.value)"
        >
          {{ k.label }}
        </button>
      </div>
      <span v-if="kind && !loading" class="text-xs text-zinc-500">
        {{ kindLabel }} {{ shownFiles }} 个，文件夹仍会显示
      </span>
      <span class="ml-auto text-xs text-zinc-500">按住 Shift 点击勾选框可连续多选</span>
    </div>

    <p v-if="multi" class="mb-3 text-xs text-amber-300">
      列表来自「{{ sel.nameOf(browseSerial) }}」；上传、新建、重命名、删除、下载、备份将作用于全部 {{ sel.active.length }} 台设备的相同路径。
    </p>

    <div v-if="checked.size" class="mb-3 flex items-center gap-2 text-sm">
      <span class="text-zinc-400">已选 {{ checked.size }} 项</span>
      <button class="btn-ghost !py-1" @click="download([...checked], $event)">下载</button>
      <button class="btn-danger !py-1" @click="remove([...checked])">删除</button>
    </div>

    <!-- 列表在卡片内滚动，路径栏与操作栏保持固定 -->
    <div class="card min-h-0 overflow-auto">
      <table class="grid-table" :style="table.style">
        <TableHead :table="table" />
        <tbody>
          <tr v-if="loading">
            <td colspan="5" class="py-10 text-center text-zinc-500">加载中…</td>
          </tr>
          <tr
            v-for="e in table.sorted"
            v-else
            :key="e.name"
            class="hover:bg-zinc-900"
            :class="{ 'bg-zinc-900': menu?.entry.name === e.name }"
            @contextmenu.prevent="openMenu($event, e)"
          >
            <!-- 复选框列仅 36px：去掉右内边距和默认外边距，否则复选框溢出后显示省略号 -->
            <td class="!pr-0">
              <input
                type="checkbox"
                class="m-0 align-middle accent-emerald-500"
                :checked="checked.has(e.name)"
                :aria-label="`选择 ${e.name}`"
                @click="range.click(e.name, $event)"
              />
              <!-- 旧逻辑：@change="toggle(e.name)"，change 事件拿不到 Shift 状态 -->
            </td>
            <td>
              <button
                class="flex max-w-full items-center gap-2 text-left"
                :title="canDragOut ? `${e.name}（可拖到访达下载）` : e.name"
                :class="e.isDir ? 'text-sky-300 hover:underline' : 'cursor-default text-zinc-200'"
                @pointerdown="dragOut.start(e, $event)"
                @click.capture="dragOut.onClick"
                @click="e.isDir && enter(e)"
              >
                <span class="text-zinc-500">{{ e.isDir ? '▸' : '·' }}</span>
                <span class="truncate">{{ e.name }}</span><span v-if="e.isLink" class="text-xs text-zinc-500">（链接）</span>
              </button>
            </td>
            <td class="text-right font-mono text-xs text-zinc-400"><span>{{ e.isDir ? '-' : fmtBytes(e.size) }}</span></td>
            <td class="text-xs text-zinc-500"><span>{{ fmtTime(e.mtime * 1000) }}</span></td>
            <td class="text-right">
              <div class="flex justify-end gap-1.5">
                <button class="btn-ghost !px-2 !py-1 text-xs" @click="download([e.name], $event)">下载</button>
                <button class="btn-danger !px-2 !py-1 text-xs" @click="remove([e.name])">删除</button>
              </div>
            </td>
          </tr>
          <tr v-if="!loading && !entries.length">
            <td colspan="5" class="py-10 text-center text-zinc-500">空目录或无权限读取</td>
          </tr>
          <tr v-else-if="!loading && !shown.length">
            <td colspan="5" class="py-10 text-center text-zinc-500">当前目录没有{{ kindLabel }}文件</td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>

  <!-- 拖入提示：覆盖整个窗口，写明目标目录与设备数；pointer-events-none 不影响原生拖放 -->
  <div
    v-if="dropCount"
    class="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-8"
    role="status"
  >
    <div class="max-w-full rounded-lg border-2 border-dashed border-emerald-500 bg-zinc-900 px-10 py-8 text-center shadow-2xl">
      <p class="text-base font-semibold text-zinc-50">松开上传 {{ dropCount }} 项</p>
      <p class="mt-2 font-mono text-sm break-all text-zinc-300">{{ path }}</p>
      <p class="mt-1 text-sm text-zinc-400">
        {{ multi ? `全部 ${sel.active.length} 台所选设备` : sel.nameOf(browseSerial!) }}，同名文件会被覆盖
      </p>
    </div>
  </div>

  <ContextMenu v-if="menu" :x="menu.x" :y="menu.y" :items="menuItems" @close="menu = null" />

  <Modal v-if="renaming" title="重命名" @close="renaming = null">
    <input ref="renameInput" v-model="newName" class="input" aria-label="新名称" @keydown.enter="!$event.isComposing && rename()" />
    <p v-if="multi" class="mt-2 text-xs text-amber-300">将在全部 {{ sel.active.length }} 台所选设备的相同路径上重命名</p>
    <template #footer>
      <button class="btn-ghost" @click="renaming = null">取消</button>
      <button class="btn-primary" :disabled="!canRename" @click="rename">确定</button>
    </template>
  </Modal>

  <Modal v-if="showMkdir" title="新建文件夹" @close="showMkdir = false">
    <input v-model="mkdirName" class="input" placeholder="文件夹名称" @keyup.enter="mkdirName.trim() && mkdir()" />
    <template #footer>
      <button class="btn-ghost" @click="showMkdir = false">取消</button>
      <button class="btn-primary" :disabled="!mkdirName.trim()" @click="mkdir">创建</button>
    </template>
  </Modal>

  <BackupDialog v-if="showBackup" :serials="[...sel.active]" :initial-paths="backupPaths" @close="showBackup = false" />
</template>
