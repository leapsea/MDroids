<script setup lang="ts">
/**
 * 应用包名输入：可直接手填，也可从目标设备已安装的应用中筛选选择。
 * 应用列表在首次聚焦时按需读取（多台设备取并集），离线或未指定设备时只能手填。
 */
import { computed, ref, watch } from 'vue'
import { api, type AppInfo } from '../api'
import { runBatch } from '../lib/batch'

const model = defineModel<string>({ required: true })
const props = defineProps<{ serials: string[] }>()

const MAX_SHOWN = 80
const apps = ref<(AppInfo & { count: number })[]>([])
const loadedFor = ref('')
const loading = ref(false)
const open = ref(false)
const includeSystem = ref(false)
const active = ref(0)

/** 读取所选设备的应用并合并；count 为安装了该应用的设备数 */
async function load() {
  const key = `${props.serials.join(',')}|${includeSystem.value}`
  if (!props.serials.length || loadedFor.value === key) return
  loading.value = true
  try {
    const results = await runBatch(props.serials, (s) => api.listApps(s, includeSystem.value), 4)
    const map = new Map<string, AppInfo & { count: number }>()
    for (const r of results)
      for (const a of r.value ?? []) {
        const prev = map.get(a.package)
        map.set(a.package, prev ? { ...prev, count: prev.count + 1 } : { ...a, count: 1 })
      }
    // 用户应用在前，同类按包名排序
    apps.value = [...map.values()].sort((a, b) => Number(a.system) - Number(b.system) || a.package.localeCompare(b.package))
    loadedFor.value = key
  } finally {
    loading.value = false
  }
}

const shown = computed(() => {
  const k = model.value.trim().toLowerCase()
  const list = k ? apps.value.filter((a) => a.package.toLowerCase().includes(k)) : apps.value
  return list.slice(0, MAX_SHOWN)
})
const total = computed(() => {
  const k = model.value.trim().toLowerCase()
  return k ? apps.value.filter((a) => a.package.toLowerCase().includes(k)).length : apps.value.length
})

watch(includeSystem, load)
watch(shown, () => (active.value = 0))

function onFocus() {
  open.value = true
  load()
}

function pick(pkg: string) {
  model.value = pkg
  open.value = false
}

function onKey(e: KeyboardEvent) {
  if (!open.value || !shown.value.length) return
  if (e.key === 'ArrowDown') active.value = (active.value + 1) % shown.value.length
  else if (e.key === 'ArrowUp') active.value = (active.value - 1 + shown.value.length) % shown.value.length
  else if (e.key === 'Enter') pick(shown.value[active.value].package)
  else if (e.key === 'Escape') open.value = false
  else return
  e.preventDefault()
}

// 延迟关闭：让列表项的 mousedown 先生效
function onBlur() {
  setTimeout(() => (open.value = false), 150)
}
</script>

<template>
  <div class="relative min-w-0 flex-1">
    <input
      v-model="model"
      class="input font-mono"
      placeholder="输入或从列表选择包名，如 com.example.app"
      autocomplete="off"
      spellcheck="false"
      @focus="onFocus"
      @blur="onBlur"
      @input="open = true"
      @keydown="onKey"
    />
    <div
      v-if="open"
      class="absolute top-full right-0 left-0 z-50 mt-1 overflow-hidden rounded-md border border-zinc-700 bg-zinc-900 shadow-xl"
    >
      <div class="flex items-center justify-between border-b border-zinc-800 px-2.5 py-1.5 text-xs text-zinc-500">
        <span>
          <template v-if="!serials.length">目标设备都不在线，无法读取应用列表，请手动填写</template>
          <template v-else-if="loading">正在读取 {{ serials.length }} 台设备的应用…</template>
          <template v-else>{{ total }} 个应用{{ total > MAX_SHOWN ? `，显示前 ${MAX_SHOWN} 个，继续输入可筛选` : '' }}</template>
        </span>
        <label v-if="serials.length" class="flex items-center gap-1" @mousedown.prevent>
          <input v-model="includeSystem" type="checkbox" class="accent-emerald-500" />系统应用
        </label>
      </div>
      <div class="max-h-60 overflow-auto">
        <button
          v-for="(a, i) in shown"
          :key="a.package"
          type="button"
          class="flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-sm hover:bg-zinc-800"
          :class="{ 'bg-zinc-800': i === active }"
          @mousedown.prevent="pick(a.package)"
        >
          <span class="min-w-0 flex-1 truncate font-mono text-zinc-100">{{ a.package }}</span>
          <span v-if="a.system" class="badge bg-zinc-800 text-zinc-400">系统</span>
          <span v-if="serials.length > 1" class="shrink-0 text-xs text-zinc-500">{{ a.count }}/{{ serials.length }}</span>
        </button>
        <div v-if="!loading && serials.length && !shown.length" class="px-2.5 py-3 text-xs text-zinc-500">
          没有匹配的应用，可直接使用输入的包名
        </div>
      </div>
    </div>
  </div>
</template>
