<script setup lang="ts">
/**
 * 传输任务行：名称与状态、进度条、已传 / 总大小、速度与剩余时间、目标路径。
 * 总量未知或超出 sync 协议可表示范围（bytes > total）时显示不确定进度条。
 */
import { computed } from 'vue'
import { useDownloads, isTerminal, type DownloadTask } from '../stores/downloads'
import { useDevices } from '../stores/devices'
import { useToast } from '../stores/toast'
import { deviceName, fmtBytes, fmtDuration } from '../lib/format'

const props = defineProps<{ task: DownloadTask }>()

const downloads = useDownloads()
const devices = useDevices()
const toast = useToast()

const STATUS_TEXT: Record<DownloadTask['status'], string> = {
  queued: '等待中',
  planning: '准备中',
  running: '下载中',
  done: '已完成',
  failed: '失败',
  cancelled: '已取消',
}

const t = computed(() => props.task)
const statusText = computed(() =>
  t.value.kind === 'upload' && t.value.status === 'running' ? '上传中' : STATUS_TEXT[t.value.status],
)
const device = computed(() => {
  const d = devices.bySerial(t.value.serial)
  return d ? deviceName(d) : t.value.serial
})
/** 可信总量：sync v1 的 u32 回绕会导致 bytes 超过 total，此时按未知处理 */
const total = computed(() => (t.value.total && t.value.bytes <= t.value.total ? t.value.total : null))
const percent = computed(() => {
  if (t.value.status === 'done') return 100
  return total.value ? Math.min(100, (t.value.bytes / total.value) * 100) : null
})
const indeterminate = computed(
  () => t.value.status === 'planning' || (t.value.status === 'running' && percent.value === null),
)
const remaining = computed(() =>
  t.value.status === 'running' && total.value && t.value.speed > 0
    ? fmtDuration((total.value - t.value.bytes) / t.value.speed)
    : null,
)
const sizeText = computed(() => {
  if (t.value.status === 'queued') return '等待同设备的前序任务'
  if (t.value.status === 'planning') return t.value.isDir ? '正在统计文件…' : '正在连接设备…'
  const done = fmtBytes(t.value.bytes)
  return total.value ? `${done} / ${fmtBytes(total.value)}` : done
})

async function reveal() {
  try {
    await downloads.reveal(t.value.id)
  } catch (e) {
    toast.err(e)
  }
}

async function cancel() {
  try {
    await downloads.cancel(t.value.id)
  } catch (e) {
    toast.err(e)
  }
}
</script>

<template>
  <li class="group px-4 py-3">
    <div class="flex items-center gap-2">
      <span class="shrink-0 text-zinc-500" :title="t.isDir ? '文件夹' : '文件'">
        <svg v-if="t.isDir" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.6l1.4 1.5h5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z" />
        </svg>
        <svg v-else width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M4 2h5l3 3v8.5a.5.5 0 0 1-.5.5h-7a.5.5 0 0 1-.5-.5z M9 2v3h3" />
        </svg>
      </span>
      <span class="min-w-0 flex-1 truncate text-sm text-zinc-100" :title="t.remote">{{ t.name }}</span>
      <span
        class="badge"
        :class="{
          'bg-zinc-800 text-zinc-400': t.status === 'queued' || t.status === 'cancelled',
          'bg-sky-900 text-sky-300': t.status === 'planning' || t.status === 'running',
          'bg-emerald-900 text-emerald-300': t.status === 'done',
          'bg-rose-900 text-rose-300': t.status === 'failed',
        }"
        >{{ t.cancelling ? '取消中…' : statusText }}</span
      >
    </div>

    <!-- 进度条：完成为绿色、失败为红色、已取消为灰色 -->
    <div
      class="relative mt-2 h-1.5 overflow-hidden rounded-full bg-zinc-800"
      role="progressbar"
      :aria-valuenow="percent ?? undefined"
      aria-valuemin="0"
      aria-valuemax="100"
    >
      <div
        v-if="indeterminate"
        class="progress-indeterminate absolute inset-y-0 left-0 w-2/5 rounded-full bg-sky-500"
      />
      <div
        v-else
        class="h-full rounded-full transition-[width] duration-300 ease-out"
        :class="{
          'bg-sky-500': t.status === 'running',
          'bg-emerald-500': t.status === 'done',
          'bg-rose-500': t.status === 'failed',
          'bg-zinc-600': t.status === 'cancelled' || t.status === 'queued',
        }"
        :style="{ width: `${percent ?? 0}%` }"
      />
    </div>

    <div class="mt-1.5 flex items-center gap-2 text-xs whitespace-nowrap text-zinc-400">
      <span class="font-mono">{{ sizeText }}</span>
      <span v-if="percent !== null && !isTerminal(t.status)" class="font-mono">{{ percent.toFixed(0) }}%</span>
      <span v-if="t.isDir && t.totalFiles && t.status !== 'planning'" class="truncate text-zinc-500">
        · {{ t.files }}/{{ t.totalFiles }} 个文件
      </span>
      <span class="ml-auto flex items-center gap-2 font-mono">
        <span v-if="t.status === 'running'" class="text-sky-300">{{ fmtBytes(Math.round(t.speed)) }}/s</span>
        <span v-if="remaining" class="text-zinc-500">剩余 {{ remaining }}</span>
      </span>
    </div>

    <!-- 设备 → 保存路径（上传为 本机 → 设备路径），操作按钮与之同行以压缩纵向空间 -->
    <div class="mt-1.5 flex items-center gap-1.5 text-xs text-zinc-500">
      <span v-if="t.kind === 'upload'" class="shrink-0">本机 → {{ device }}</span>
      <template v-else>
        <span class="shrink-0">{{ device }}</span>
        <span class="shrink-0">→</span>
      </template>
      <span class="min-w-0 flex-1 truncate font-mono" :title="t.dest">{{ t.dest }}</span>
      <button
        v-if="!isTerminal(t.status)"
        class="btn-risk shrink-0 !px-2 !py-0.5 text-xs focus-visible:ring-1 focus-visible:ring-rose-500 focus-visible:outline-none"
        :disabled="t.cancelling"
        @click="cancel"
      >
        {{ t.cancelling ? '取消中…' : '取消' }}
      </button>
      <button
        v-if="t.kind === 'download' && t.status !== 'queued'"
        class="btn-ghost shrink-0 !px-2 !py-0.5 text-xs focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none"
        :disabled="t.status === 'planning'"
        title="在文件管理器中显示"
        @click="reveal"
      >
        打开目录
      </button>
      <button
        v-if="isTerminal(t.status)"
        class="btn-ghost shrink-0 !px-2 !py-0.5 text-xs focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none"
        @click="downloads.remove(t.id)"
      >
        移除
      </button>
    </div>
    <p v-if="t.status === 'running' && t.isDir && t.current" class="mt-0.5 truncate font-mono text-xs text-zinc-600" :title="t.current">
      {{ t.current }}
    </p>
    <p v-if="t.error" class="mt-1 line-clamp-2 text-xs text-rose-400" :title="t.error">{{ t.error }}</p>

  </li>
</template>
