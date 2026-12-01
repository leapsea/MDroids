<script setup lang="ts">
/**
 * 入口 Activity 输入：可留空（自动识别桌面 / 电视桌面入口），也可从应用的入口页面列表中选择或手填。
 * 列表取第一台在线目标设备，在包名变化后首次聚焦时读取。
 */
import { computed, ref, watch } from 'vue'
import { api } from '../api'

const model = defineModel<string>({ default: '' })
const props = defineProps<{ package: string; serials: string[] }>()

const list = ref<string[]>([])
/** 自动启动会使用的桌面入口；null 表示该应用没有桌面入口，必须指定 */
const launcher = ref<string | null>(null)
const loadedFor = ref('')
const loading = ref(false)
const error = ref('')
const open = ref(false)

const pkg = computed(() => props.package.trim())

async function load() {
  const serial = props.serials[0]
  const key = `${serial}|${pkg.value}`
  if (!serial || !pkg.value || loadedFor.value === key) return
  loading.value = true
  error.value = ''
  try {
    const r = await api.listActivities(serial, pkg.value)
    list.value = r.activities
    launcher.value = r.launcher
    loadedFor.value = key
  } catch (e) {
    list.value = []
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

// 换了应用后清空旧列表；已填的 Activity 不属于新应用时也一并清掉
watch(pkg, (p, old) => {
  list.value = []
  loadedFor.value = ''
  if (old && model.value.startsWith(`${old}/`)) model.value = ''
  void p
})

/** 列表项以「包名/类名」形式返回，属于本应用的显示为短名 */
const short = (c: string) => (c.startsWith(`${pkg.value}/`) ? c.slice(pkg.value.length + 1) : c)

const shown = computed(() => {
  const k = model.value.trim().toLowerCase()
  return k ? list.value.filter((c) => c.toLowerCase().includes(k)) : list.value
})

function pick(c: string) {
  model.value = short(c)
  open.value = false
}

function onFocus() {
  open.value = true
  load()
}
function onBlur() {
  setTimeout(() => (open.value = false), 150)
}
</script>

<template>
  <div class="relative min-w-0 flex-1">
    <input
      v-model="model"
      class="input font-mono"
      placeholder="入口 Activity（可选，留空自动识别）"
      autocomplete="off"
      spellcheck="false"
      :disabled="!pkg"
      @focus="onFocus"
      @blur="onBlur"
      @input="open = true"
      @keydown.esc="open = false"
    />
    <div
      v-if="open && pkg"
      class="absolute top-full right-0 left-0 z-50 mt-1 overflow-hidden rounded-md border border-zinc-700 bg-zinc-900 shadow-xl"
    >
      <div class="border-b border-zinc-800 px-2.5 py-1.5 text-xs text-zinc-500">
        <template v-if="!serials.length">目标设备都不在线，无法读取入口列表，可手动填写类名</template>
        <template v-else-if="loading">正在读取 {{ pkg }} 的入口页面…</template>
        <template v-else-if="error">{{ error }}</template>
        <template v-else-if="launcher">{{ list.length }} 个入口页面；留空将自动使用标「默认」的桌面入口</template>
        <template v-else-if="list.length">
          <span class="text-amber-300">该应用没有桌面入口，必须选择一个页面才能启动</span>
        </template>
        <template v-else>未找到可启动的页面，可手动填写类名</template>
      </div>
      <div class="max-h-52 overflow-auto">
        <button
          v-for="c in shown"
          :key="c"
          type="button"
          class="flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-sm hover:bg-zinc-800"
          @mousedown.prevent="pick(c)"
        >
          <span class="min-w-0 flex-1 truncate font-mono text-zinc-100" :title="c">{{ short(c) }}</span>
          <span v-if="c === launcher" class="badge bg-emerald-900 text-emerald-300">默认</span>
        </button>
      </div>
    </div>
  </div>
</template>
