<script setup lang="ts">
/**
 * 页面顶部设备筛选条：展示当前操作的设备，点击打开设备选择弹窗。
 * 状态存于 useDeviceSelection，应用管理与文件管理共用同一批设备。
 */
import { ref } from 'vue'
import DevicePicker from './DevicePicker.vue'
import { useDeviceSelection } from '../stores/selection'

const sel = useDeviceSelection()
const showPicker = ref(false)
const MAX_CHIPS = 6
</script>

<template>
  <div class="flex items-center gap-2 border-b border-zinc-800 px-6 py-2.5">
    <span class="shrink-0 text-xs text-zinc-500">操作设备</span>
    <div class="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
      <span v-if="!sel.active.length" class="text-sm text-zinc-500">未选择</span>
      <span
        v-for="s in sel.active.slice(0, MAX_CHIPS)"
        :key="s"
        class="badge gap-1 bg-zinc-800 text-zinc-200"
        :title="s"
      >
        <span class="h-1.5 w-1.5 rounded-full bg-emerald-500" />{{ sel.nameOf(s) }}
      </span>
      <span v-if="sel.active.length > MAX_CHIPS" class="text-xs text-zinc-500">
        等 {{ sel.active.length }} 台
      </span>
    </div>
    <button class="btn-ghost shrink-0" @click="showPicker = true">选择设备…</button>
  </div>

  <DevicePicker
    v-if="showPicker"
    :model-value="sel.active"
    title="选择操作设备"
    @confirm="sel.set"
    @close="showPicker = false"
  />
</template>
