<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ask } from '@tauri-apps/plugin-dialog'
import PageHeader from '../components/PageHeader.vue'
import { api, type AdbSource, type Dashboard, type ToolInfo } from '../api'
import { useDevices } from '../stores/devices'
import { useToast } from '../stores/toast'
import { fmtBytes } from '../lib/format'

const devices = useDevices()
const toast = useToast()
const dash = ref<Dashboard | null>(null)
const latest = ref<string | null>(null)
const checking = ref(false)
const busy = ref<string | null>(null)
const progress = ref<{ what: string; downloaded: number; total: number | null; stage: string } | null>(null)
let unlisten: UnlistenFn | null = null

async function load() {
  dash.value = await api.getDashboard()
}

async function checkLatest() {
  checking.value = true
  try {
    latest.value = await api.checkPlatformToolsLatest()
  } catch (e) {
    toast.err(e)
  } finally {
    checking.value = false
  }
}

async function download() {
  busy.value = 'download'
  try {
    const info = await api.downloadPlatformTools()
    toast.ok(`内置 platform-tools ${info.version ?? ''} 已就绪`)
    await load()
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
    progress.value = null
  }
}

/** 切换来源：内置环境的「启用 / 禁用」即在内置与本机之间切换 */
async function use(source: AdbSource) {
  busy.value = source
  try {
    dash.value = await api.usePlatformTools(source)
    toast.ok(source === 'managed' ? '已启用内置环境' : '已切换到本机环境')
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
  }
}

async function removeManaged() {
  const inUse = dash.value?.source === 'managed'
  const tip = inUse
    ? dash.value?.system
      ? '删除内置 platform-tools？删除后将自动切换到本机环境。'
      : '删除内置 platform-tools？本机环境也没有 adb，删除后 adb 将不可用，直到重新下载。'
    : '删除内置 platform-tools？'
  if (!(await ask(tip, { title: '删除内置环境', kind: 'warning' }))) return
  busy.value = 'delete'
  try {
    dash.value = await api.deletePlatformTools()
    toast.ok('已删除内置环境')
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
  }
}

async function restart() {
  busy.value = 'restart'
  try {
    await api.restartAdbServer()
    toast.ok('adb server 已重启')
    await load()
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
  }
}

async function downloadScrcpy() {
  busy.value = 'scrcpy'
  try {
    await api.downloadScrcpyServer()
    toast.ok('scrcpy-server 已就绪')
    await load()
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
    progress.value = null
  }
}

// ---------- scrcpy-server 版本 ----------
const scrcpyLatest = ref<string | null>(null)
const scrcpyChecking = ref(false)
const scrcpyCustom = computed(() => !!dash.value && dash.value.scrcpyVersion !== dash.value.scrcpyBuiltinVersion)
const scrcpyOutdated = computed(() => !!(scrcpyLatest.value && dash.value && cmp(scrcpyLatest.value, dash.value.scrcpyVersion) > 0))

async function checkScrcpy() {
  scrcpyChecking.value = true
  try {
    scrcpyLatest.value = await api.checkScrcpyLatest()
  } catch (e) {
    toast.err(e)
  } finally {
    scrcpyChecking.value = false
  }
}

/** 切换版本：后端先下载成功再切换；version 为 null 恢复内置版本 */
async function useScrcpy(version: string | null) {
  if (version) {
    const tip =
      `切换到 scrcpy-server v${version}？\n` +
      `本应用的投屏按 v${dash.value!.scrcpyBuiltinVersion} 适配，新版本可能改动通信格式导致投屏异常。` +
      '切换后请打开一次投屏验证，如有问题可随时「恢复内置版本」。'
    if (!(await ask(tip, { title: '切换 scrcpy-server', kind: 'warning' }))) return
  }
  busy.value = 'scrcpy'
  try {
    dash.value = await api.useScrcpyVersion(version)
    toast.ok(version ? `已切换到 v${version}，对新打开的投屏窗口生效` : '已恢复内置版本')
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = null
    progress.value = null
  }
}

// 版本比较：35.0.2 vs 34.0.5
function cmp(a: string, b: string): number {
  const pa = a.split('.').map(Number)
  const pb = b.split('.').map(Number)
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0)
    if (d) return d
  }
  return 0
}

const rows = computed(() => {
  const d = dash.value
  if (!d) return []
  const r: { source: AdbSource; title: string; info: ToolInfo | null }[] = [
    { source: 'managed', title: '内置环境', info: d.managed },
    { source: 'system', title: '本机环境', info: d.system },
  ]
  return r
})

const managedOutdated = computed(() => {
  const v = dash.value?.managed.version
  return !!(latest.value && (!v || cmp(latest.value, v) > 0))
})

onMounted(async () => {
  unlisten = await listen<typeof progress.value>('toolchain:progress', (e) => (progress.value = e.payload))
  await load().catch(toast.err)
  // platform-tools 与 scrcpy-server 的远端版本均不自动查询，由用户点击「检查」/「检查更新」触发
})
onUnmounted(() => unlisten?.())
</script>

<template>
  <PageHeader title="仪表盘" :sub="dash ? `平台：${dash.platform}` : ''">
    <button class="btn-ghost" :disabled="!!busy" @click="restart">重启 adb server</button>
  </PageHeader>

  <div v-if="dash" class="space-y-6 p-6">
    <section class="grid grid-cols-4 gap-4">
      <div class="card p-4">
        <div class="text-xs text-zinc-500">adb server</div>
        <div class="mt-1 text-2xl font-semibold" :class="devices.adb.running ? 'text-emerald-400' : 'text-rose-400'">
          {{ devices.adb.running ? `v${devices.adb.version}` : '未运行' }}
        </div>
        <div v-if="devices.adb.error" class="mt-1 line-clamp-2 text-xs text-rose-400">{{ devices.adb.error }}</div>
      </div>
      <div class="card p-4">
        <div class="text-xs text-zinc-500">在线设备</div>
        <div class="mt-1 text-2xl font-semibold text-zinc-50">{{ devices.stats.online }}</div>
      </div>
      <div class="card p-4">
        <div class="text-xs text-zinc-500">待授权</div>
        <div class="mt-1 text-2xl font-semibold text-amber-400">{{ devices.stats.unauthorized }}</div>
      </div>
      <div class="card p-4">
        <div class="text-xs text-zinc-500">离线 / 已知</div>
        <div class="mt-1 text-2xl font-semibold text-zinc-400">{{ devices.stats.offline }}</div>
      </div>
    </section>

    <section class="card">
      <div class="flex items-center gap-3 border-b border-zinc-800 px-4 py-3">
        <h2 class="text-sm font-semibold text-zinc-100">platform-tools</h2>
        <div class="ml-auto flex items-center gap-2 text-xs">
          <span class="text-zinc-400">
            远端最新：
            <b class="text-zinc-100">{{ checking ? '查询中…' : (latest ?? '未检查') }}</b>
          </span>
          <button class="btn-ghost" :disabled="checking" @click="checkLatest">检查</button>
        </div>
      </div>
      <table class="grid-table">
        <thead>
          <tr>
            <th class="w-36">来源</th>
            <th>路径</th>
            <th class="w-28">版本</th>
            <th class="w-80 text-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in rows" :key="r.source">
            <td>
              <div class="flex items-center gap-2">
                <span class="font-medium whitespace-nowrap text-zinc-100">{{ r.title }}</span>
                <span v-if="dash.source === r.source" class="badge bg-emerald-900 text-emerald-300">使用中</span>
              </div>
            </td>
            <td class="font-mono text-xs break-all text-zinc-400">
              <span>{{ r.info?.exists ? r.info.dir : r.source === 'managed' ? '尚未下载' : '未找到' }}</span>
            </td>
            <td>
              <span v-if="r.info?.exists" class="font-mono">{{ r.info.version ?? '未知' }}</span>
              <span v-else class="text-zinc-600">-</span>
              <span
                v-if="r.source === 'managed' && managedOutdated && r.info?.exists"
                class="badge ml-1 bg-amber-900 text-amber-300"
                >可更新</span
              >
            </td>
            <td class="text-right">
              <div class="flex justify-end gap-2">
                <!-- 内置环境：下载 / 更新 / 启用·禁用 / 删除 -->
                <template v-if="r.source === 'managed'">
                  <button
                    v-if="!r.info?.exists"
                    class="btn-primary"
                    :disabled="!!busy || !dash.downloadUrl"
                    @click="download"
                  >
                    下载
                  </button>
                  <button v-else-if="managedOutdated" class="btn-primary" :disabled="!!busy" @click="download">更新</button>
                  <template v-if="r.info?.exists">
                    <button
                      v-if="dash.source === 'managed'"
                      class="btn-ghost"
                      :disabled="!!busy || !dash.system"
                      :title="dash.system ? '停用内置环境，切换到本机环境' : '本机环境没有 adb，无法禁用'"
                      @click="use('system')"
                    >
                      禁用
                    </button>
                    <button v-else class="btn-ghost" :disabled="!!busy" @click="use('managed')">启用</button>
                    <button class="btn-danger" :disabled="!!busy" @click="removeManaged">删除</button>
                  </template>
                </template>
                <!-- 本机环境：仅切换使用 -->
                <button
                  v-else
                  class="btn-ghost"
                  :disabled="!!busy || !r.info?.exists || dash.source === 'system'"
                  @click="use('system')"
                >
                  使用
                </button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="progress && progress.stage === 'download'" class="border-t border-zinc-800 px-4 py-3">
        <div class="mb-1 flex justify-between text-xs text-zinc-400">
          <span>正在下载 {{ progress.what }}</span>
          <span>{{ fmtBytes(progress.downloaded) }}{{ progress.total ? ` / ${fmtBytes(progress.total)}` : '' }}</span>
        </div>
        <div class="h-1.5 overflow-hidden rounded bg-zinc-800">
          <div
            class="h-full bg-emerald-500 transition-all"
            :style="{ width: progress.total ? `${(progress.downloaded / progress.total) * 100}%` : '30%' }"
          />
        </div>
      </div>
    </section>

    <section class="grid grid-cols-2 gap-4">
      <!-- scrcpy-server：当前版本 / 远端最新 / 下载、更新、恢复内置 -->
      <div class="card flex items-center gap-4 p-4">
        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2 text-sm font-semibold text-zinc-100">
            scrcpy-server v{{ dash.scrcpyVersion }}
            <span v-if="scrcpyCustom" class="badge bg-amber-900 text-amber-300">已切换</span>
            <span v-else class="badge bg-zinc-800 text-zinc-400">内置</span>
          </div>
          <div class="text-xs text-zinc-500">
            <template v-if="scrcpyCustom">内置 v{{ dash.scrcpyBuiltinVersion }}；若投屏异常请恢复内置版本</template>
            <template v-else>{{ dash.scrcpyDownloaded ? '已就绪，投屏控制可用' : '首次投屏时会自动下载，也可手动下载' }}</template>
          </div>
          <div class="mt-1 text-xs text-zinc-400">
            远端最新：<b class="text-zinc-100">{{ scrcpyChecking ? '查询中…' : scrcpyLatest ? `v${scrcpyLatest}` : '未检查' }}</b>
            <span v-if="scrcpyLatest && !scrcpyOutdated" class="ml-1 text-emerald-400">已是最新</span>
          </div>
        </div>
        <div class="flex shrink-0 flex-col items-end gap-1.5">
          <div class="flex gap-1.5">
            <button class="btn-ghost !py-1" :disabled="scrcpyChecking" @click="checkScrcpy">检查更新</button>
            <button v-if="!dash.scrcpyDownloaded" class="btn-ghost !py-1" :disabled="!!busy" @click="downloadScrcpy">
              下载
            </button>
          </div>
          <button
            v-if="scrcpyOutdated"
            class="btn-caution !py-1"
            :disabled="!!busy"
            @click="useScrcpy(scrcpyLatest)"
          >
            {{ busy === 'scrcpy' ? '下载中…' : `更新到 v${scrcpyLatest}` }}
          </button>
          <button v-if="scrcpyCustom" class="btn-ghost !py-1" :disabled="!!busy" @click="useScrcpy(null)">恢复内置版本</button>
        </div>
      </div>
      <div class="card flex items-center gap-4 p-4">
        <div class="flex-1">
          <div class="text-sm font-semibold text-zinc-100">WiFi 备份 agent</div>
          <div class="text-xs text-zinc-500">
            {{ dash.agentAvailable ? 'mdroids-agent.jar 已打包' : '未构建：执行 agent/build.sh 后重新编译应用' }}
          </div>
        </div>
        <span
          class="badge"
          :class="dash.agentAvailable ? 'bg-emerald-900 text-emerald-300' : 'bg-zinc-800 text-zinc-400'"
        >
          {{ dash.agentAvailable ? '可用' : '不可用' }}
        </span>
      </div>
    </section>
  </div>
</template>
