<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import { useDevices } from './stores/devices'
import { useToast } from './stores/toast'
import { useGroups } from './stores/groups'
import { api } from './api'
import { useTheme, type ThemeMode } from './stores/theme'

const route = useRoute()
const devices = useDevices()
const toast = useToast()
const theme = useTheme()

const themeModes: { value: ThemeMode; label: string }[] = [
  { value: 'light', label: '日间' },
  { value: 'dark', label: '夜间' },
  { value: 'system', label: '自动' },
]
const bare = computed(() => route.meta.bare === true)

const nav = [
  { to: '/dashboard', label: '仪表盘' },
  { to: '/devices', label: '设备' },
  { to: '/apps', label: '应用管理' },
  { to: '/files', label: '文件管理' },
  { to: '/tasks', label: '定时任务' },
  { to: '/discovery', label: '设备发现' },
  { to: '/settings', label: '设置' },
]

onMounted(() => {
  if (!bare.value) {
    devices.init().catch(toast.err)
    useGroups().init().catch(toast.err)
  }
  window.addEventListener('click', closeShotMenu)
  window.addEventListener('keydown', onEsc)
})
onUnmounted(() => {
  window.removeEventListener('click', closeShotMenu)
  window.removeEventListener('keydown', onEsc)
})

/** 手动启动 adb server；状态由后台循环通过 adb:status 事件回写 */
const startingAdb = ref(false)
async function startAdb() {
  startingAdb.value = true
  try {
    await api.restartAdbServer()
    devices.adb = await api.getAdbStatus()
    toast.ok('adb server 已启动')
  } catch (e) {
    toast.err(e)
  } finally {
    startingAdb.value = false
  }
}

/** 截图提示的右键菜单；菜单打开期间暂停该提示的自动消失 */
const shotMenu = ref<{ id: number; path: string; x: number; y: number } | null>(null)

function openShot(path: string) {
  api.openScreenshot(path).catch(toast.err)
}

function showShotMenu(e: MouseEvent, id: number, path: string) {
  closeShotMenu()
  toast.hold(id)
  // 菜单宽约 150px、高约 80px，贴近屏幕右下角时向左上展开
  const x = Math.min(e.clientX, window.innerWidth - 160)
  const y = Math.min(e.clientY, window.innerHeight - 90)
  shotMenu.value = { id, path, x, y }
}

function closeShotMenu() {
  if (!shotMenu.value) return
  toast.release(shotMenu.value.id)
  shotMenu.value = null
}

function onEsc(e: KeyboardEvent) {
  if (e.key === 'Escape') closeShotMenu()
}

function menuAction(kind: 'open' | 'reveal') {
  const path = shotMenu.value!.path
  closeShotMenu()
  ;(kind === 'open' ? api.openScreenshot(path) : api.revealScreenshot(path)).catch(toast.err)
}
</script>

<template>
  <RouterView v-if="bare" />
  <div v-else class="flex h-full">
    <aside class="flex w-52 shrink-0 flex-col border-r border-zinc-800 bg-zinc-900/40">
      <div class="px-5 py-5">
        <div class="text-lg font-semibold tracking-tight text-zinc-50">MDroids</div>
        <div class="mt-0.5 text-xs text-zinc-500">多设备管理平台</div>
      </div>
      <nav class="flex flex-col gap-0.5 px-3">
        <RouterLink
          v-for="n in nav"
          :key="n.to"
          :to="n.to"
          class="rounded-md px-3 py-2 text-sm text-zinc-400 hover:bg-zinc-800/70 hover:text-zinc-100"
          active-class="!bg-zinc-800 !text-zinc-50"
          >{{ n.label }}</RouterLink
        >
      </nav>
      <div class="mt-auto space-y-1 border-t border-zinc-800 px-5 py-4 text-xs">
        <div class="mb-3 flex rounded-md bg-zinc-800/70 p-0.5" role="radiogroup" aria-label="主题">
          <button
            v-for="m in themeModes"
            :key="m.value"
            type="button"
            role="radio"
            :aria-checked="theme.mode === m.value"
            class="flex-1 rounded px-2 py-1 text-zinc-400 transition-colors hover:text-zinc-100 focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none active:opacity-80"
            :class="{ '!bg-zinc-950 !text-zinc-50 shadow-sm': theme.mode === m.value }"
            :title="m.value === 'system' ? `跟随系统（当前${theme.resolved === 'dark' ? '夜间' : '日间'}）` : undefined"
            @click="theme.set(m.value)"
          >
            {{ m.label }}
          </button>
        </div>
        <div class="flex items-center gap-2">
          <span class="h-2 w-2 shrink-0 rounded-full" :class="devices.adb.running ? 'bg-emerald-500' : 'bg-rose-500'" />
          <span class="text-zinc-400" :title="devices.adb.error ?? undefined">
            adb server {{ devices.adb.running ? `v${devices.adb.version}` : '未运行' }}
          </span>
          <!-- 未运行时设备无法连接：后台每 3 秒会自动重试，这里提供手动启动并显示失败原因 -->
          <button
            v-if="!devices.adb.running"
            class="ml-auto rounded px-1.5 py-0.5 text-emerald-400 hover:bg-zinc-800 focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none disabled:opacity-40"
            :disabled="startingAdb"
            @click="startAdb"
          >
            {{ startingAdb ? '启动中…' : '启动' }}
          </button>
        </div>
        <div v-if="!devices.adb.running && devices.adb.error" class="line-clamp-2 text-rose-400" :title="devices.adb.error">
          {{ devices.adb.error }}
        </div>
        <div class="text-zinc-500">在线 {{ devices.stats.online }} / 共 {{ devices.stats.total }}</div>
      </div>
    </aside>
    <!-- 纵向弹性布局：列表页把剩余高度交给列表自身滚动（标题栏、工具栏固定）；表单类页面内容超出时整页滚动 -->
    <main class="flex min-w-0 flex-1 flex-col overflow-auto">
      <RouterView />
    </main>
  </div>

  <div class="pointer-events-none fixed right-4 bottom-4 z-50 flex w-96 flex-col gap-2">
    <template v-for="t in toast.items" :key="t.id">
      <!-- 截图结果：缩略图 + 路径；左键用系统默认程序打开，右键菜单可打开所在目录 -->
      <button
        v-if="t.kind === 'shot'"
        class="pointer-events-auto flex items-center gap-3 rounded-md border border-zinc-700 bg-zinc-900 p-2 text-left shadow-lg transition-colors hover:border-zinc-600 hover:bg-zinc-800 focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none"
        title="点击打开；右键更多操作"
        @click="openShot(t.path!)"
        @contextmenu.prevent="showShotMenu($event, t.id, t.path!)"
        @mouseenter="toast.hold(t.id)"
        @mouseleave="shotMenu?.id !== t.id && toast.release(t.id)"
      >
        <img :src="t.image" class="h-16 w-16 shrink-0 rounded bg-black object-contain" draggable="false" />
        <span class="min-w-0 flex-1">
          <span class="block text-sm text-emerald-300">{{ t.text }}</span>
          <span class="mt-0.5 block font-mono text-xs break-all text-zinc-400">{{ t.path }}</span>
        </span>
      </button>
      <div
        v-else
        class="pointer-events-auto rounded-md border px-3 py-2 text-sm shadow-lg"
        :class="{
          'border-emerald-700 bg-emerald-950 text-emerald-200': t.kind === 'ok',
          'border-rose-700 bg-rose-950 text-rose-200': t.kind === 'err',
          'border-zinc-700 bg-zinc-900 text-zinc-200': t.kind === 'info',
        }"
      >
        {{ t.text }}
      </div>
    </template>
  </div>

  <div
    v-if="shotMenu"
    class="fixed z-[60] min-w-36 rounded-md border border-zinc-700 bg-zinc-900 py-1 text-sm shadow-xl"
    :style="{ left: `${shotMenu.x}px`, top: `${shotMenu.y}px` }"
    @click.stop
  >
    <button class="block w-full px-3 py-1.5 text-left text-zinc-200 hover:bg-zinc-800" @click="menuAction('open')">
      打开
    </button>
    <button class="block w-full px-3 py-1.5 text-left text-zinc-200 hover:bg-zinc-800" @click="menuAction('reveal')">
      打开所在目录
    </button>
  </div>
</template>
