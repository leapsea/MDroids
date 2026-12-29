<script setup lang="ts">
/**
 * 传输中心（上传与下载）：页头右上角的图标 + 任务列表弹层。
 * - 图标外圈显示进行中任务的整体进度，右上角角标为进行中任务数；
 * - 作为「飞入动画」的落点注册到 useFlyToDownloads；
 * - 点击展开任务列表，点击外部或按 Esc 关闭；
 * - 列表分两组：进行中在上，按执行顺序从上到下（下载中在最上面）；已结束在下（最近结束的在前）。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import DownloadTaskItem from './DownloadTaskItem.vue'
import { isTerminal, useDownloads, type DownloadTask } from '../stores/downloads'
import { useFlyToDownloads } from '../composables/useFlyToDownloads'
import { fmtBytes } from '../lib/format'

const downloads = useDownloads()
const fly = useFlyToDownloads()

const root = ref<HTMLElement | null>(null)
const button = ref<HTMLButtonElement | null>(null)
const open = ref(false)

// 进度环：r=15 的圆周长
const RING = 2 * Math.PI * 15
const ringOffset = computed(() => RING * (1 - (downloads.overall ?? 0)))
const busy = computed(() => downloads.active.length > 0)
const finishedCount = computed(() => downloads.tasks.length - downloads.active.length)

/** 进行中分组内的先后：正在传输 / 统计中 → 排队中 */
const activeRank = (t: DownloadTask) => (t.status === 'queued' ? 1 : 0)
/**
 * 进行中的任务按执行顺序从上到下排列：store 中新任务在前，反转即为创建顺序，
 * 与实际下载顺序一致（同一设备按创建顺序依次下载），正在下载的始终在最上面
 */
const activeTasks = computed(() => [...downloads.active].reverse().sort((a, b) => activeRank(a) - activeRank(b)))
// 旧逻辑：同级保持 store 顺序（新任务在前），排队任务显示为从下往上依次开始
// const activeTasks = computed(() => [...downloads.active].sort((a, b) => activeRank(a) - activeRank(b)))
/** 已结束（完成 / 失败 / 已取消）的任务，最近结束的在前 */
const finishedTasks = computed(() =>
  downloads.tasks.filter((t) => isTerminal(t.status)).sort((a, b) => (b.finishedAt ?? 0) - (a.finishedAt ?? 0)),
)

function onDocDown(e: MouseEvent) {
  if (open.value && root.value && !root.value.contains(e.target as Node)) open.value = false
}
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape' && open.value) {
    open.value = false
    button.value?.focus()
  }
}

onMounted(() => {
  downloads.init()
  fly.register(button.value)
  document.addEventListener('mousedown', onDocDown)
  window.addEventListener('keydown', onKey)
})
onUnmounted(() => {
  fly.unregister(button.value)
  document.removeEventListener('mousedown', onDocDown)
  window.removeEventListener('keydown', onKey)
})
</script>

<template>
  <div ref="root" class="relative">
    <button
      ref="button"
      type="button"
      class="relative flex h-8 w-8 items-center justify-center rounded-md text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100 focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none active:bg-zinc-700"
      :class="{ '!bg-zinc-800 !text-zinc-100': open, '!text-sky-300': busy && !open }"
      :title="busy ? `传输中心：${downloads.active.length} 个任务进行中` : '传输中心'"
      aria-label="传输中心"
      :aria-expanded="open"
      aria-haspopup="dialog"
      @click="open = !open"
    >
      <!-- 整体进度环：仅在有可计算总量的进行中任务时显示 -->
      <svg v-if="busy" class="pointer-events-none absolute inset-0 -rotate-90" viewBox="0 0 32 32">
        <circle cx="16" cy="16" r="15" fill="none" stroke="currentColor" stroke-opacity="0.18" stroke-width="1.5" />
        <circle
          v-if="downloads.overall !== null"
          cx="16"
          cy="16"
          r="15"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          :stroke-dasharray="RING"
          :stroke-dashoffset="ringOffset"
          class="transition-[stroke-dashoffset] duration-300"
        />
      </svg>
      <svg
        width="16"
        height="16"
        viewBox="0 0 16 16"
        fill="none"
        stroke="currentColor"
        stroke-width="1.6"
        stroke-linecap="round"
        stroke-linejoin="round"
        :class="{ 'download-nudge': busy }"
      >
        <path d="M8 2v8.5M4.5 7 8 10.5 11.5 7M3 13.5h10" />
      </svg>
      <span
        v-if="downloads.badge"
        class="absolute -top-1 -right-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-rose-600 px-1 text-[10px] leading-none font-semibold text-white"
        >{{ downloads.badge > 99 ? '99+' : downloads.badge }}</span
      >
    </button>

    <Transition
      enter-active-class="transition duration-150 ease-out"
      enter-from-class="opacity-0 -translate-y-1"
      leave-active-class="transition duration-100 ease-in"
      leave-to-class="opacity-0 -translate-y-1"
    >
      <div
        v-if="open"
        class="absolute top-full right-0 z-40 mt-2 flex max-h-[70vh] w-[26rem] flex-col rounded-lg border border-zinc-700 bg-zinc-900 shadow-2xl"
        role="dialog"
        aria-label="传输任务"
      >
        <div class="flex items-center gap-2 border-b border-zinc-800 px-4 py-2.5">
          <h3 class="text-sm font-semibold text-zinc-100">传输任务</h3>
          <span class="text-xs text-zinc-500">
            进行中 {{ downloads.active.length }}
            <template v-if="busy && downloads.speed > 0"> · {{ fmtBytes(Math.round(downloads.speed)) }}/s</template>
          </span>
          <button
            class="btn-ghost ml-auto !px-2 !py-0.5 text-xs focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none"
            :disabled="!finishedCount"
            @click="downloads.clearFinished()"
          >
            清除已结束
          </button>
        </div>
        <!-- 任务结束时移到下方分组，用位移动画过渡，避免列表突然跳动 -->
        <TransitionGroup
          v-if="downloads.tasks.length"
          tag="ul"
          move-class="transition-transform duration-300 ease-out"
          class="min-h-0 flex-1 divide-y divide-zinc-800/60 overflow-auto"
        >
          <DownloadTaskItem v-for="t in activeTasks" :key="t.id" :task="t" />
          <li
            v-if="activeTasks.length && finishedTasks.length"
            key="finished-header"
            class="bg-zinc-950/40 px-4 py-1 text-xs text-zinc-500"
          >
            已结束 {{ finishedTasks.length }}
          </li>
          <DownloadTaskItem v-for="t in finishedTasks" :key="t.id" :task="t" />
        </TransitionGroup>
        <!-- 旧逻辑：按创建时间排列，已完成的任务会夹在下载中的任务之间
        <ul v-if="downloads.tasks.length" class="min-h-0 flex-1 divide-y divide-zinc-800/60 overflow-auto">
          <DownloadTaskItem v-for="t in downloads.tasks" :key="t.id" :task="t" />
        </ul>
        -->
        <div v-else class="px-4 py-10 text-center text-sm text-zinc-500">
          暂无传输任务
          <p class="mt-1 text-xs text-zinc-600">在「文件管理」中上传和下载的文件会显示在这里</p>
        </div>
      </div>
    </Transition>
  </div>
</template>
