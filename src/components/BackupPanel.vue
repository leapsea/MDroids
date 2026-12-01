<script setup lang="ts">
import { onMounted } from 'vue'
import { useBackup } from '../stores/backup'
import { useDevices } from '../stores/devices'
import { fmtBytes, deviceName } from '../lib/format'

const backup = useBackup()
const devices = useDevices()
onMounted(() => backup.init())

function name(serial: string) {
  const d = devices.bySerial(serial)
  return d ? deviceName(d) : serial
}
</script>

<template>
  <div v-if="backup.list.length" class="card m-6 mb-0">
    <div class="flex items-center border-b border-zinc-800 px-4 py-2.5">
      <h3 class="text-sm font-semibold text-zinc-100">备份任务</h3>
      <span class="ml-2 text-xs text-zinc-500">进行中 {{ backup.running.length }}</span>
      <button class="btn-ghost ml-auto !py-1 text-xs" @click="backup.clearFinished()">清除已完成</button>
    </div>
    <div class="max-h-56 divide-y divide-zinc-800/60 overflow-auto">
      <div v-for="p in backup.list" :key="`${p.jobId}/${p.serial}`" class="flex items-center gap-3 px-4 py-2 text-sm">
        <span
          class="badge"
          :class="{
            'bg-sky-900 text-sky-300': p.status === 'running',
            'bg-emerald-900 text-emerald-300': p.status === 'done',
            'bg-rose-900 text-rose-300': p.status === 'failed',
            'bg-zinc-800 text-zinc-400': p.status === 'cancelled',
          }"
          >{{ { running: '进行中', done: '完成', failed: '失败', cancelled: '已取消' }[p.status] }}</span
        >
        <span class="w-40 truncate text-zinc-200">{{ name(p.serial) }}</span>
        <span class="w-36 text-xs text-zinc-400">{{ p.files }} 个文件 · {{ fmtBytes(p.bytes) }}</span>
        <span class="min-w-0 flex-1 truncate font-mono text-xs text-zinc-500" :title="p.error ?? p.current ?? p.dest">
          {{ p.error ?? (p.current || p.dest) }}
        </span>
        <button
          v-if="p.status === 'running'"
          class="text-xs text-rose-400 hover:text-rose-300"
          @click="backup.cancel(p.jobId)"
        >
          取消
        </button>
      </div>
    </div>
  </div>
</template>
