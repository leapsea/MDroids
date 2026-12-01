<script setup lang="ts">
/**
 * cron 可视化编辑：按「每天 / 每周 / 每月 / 每隔几小时 / 每隔几分钟 / 自定义」选择，生成 5 段表达式。
 * v-model 为表达式字符串；外部传入无法识别的表达式时进入「自定义」，原样保留。
 * 下方实时预览接下来的执行时间（后端解析，与调度器使用同一套规则）。
 */
import { ref, watch } from 'vue'
import { api } from '../api'
import { fmtTime } from '../lib/format'
import { WEEKDAYS, buildCron, parseCron, type CronForm, type CronMode } from '../lib/cron'

const model = defineModel<string>({ required: true })

const modes: { value: CronMode; label: string }[] = [
  { value: 'daily', label: '每天' },
  { value: 'weekly', label: '每周' },
  { value: 'monthly', label: '每月' },
  { value: 'hourly', label: '每隔几小时' },
  { value: 'minutely', label: '每隔几分钟' },
  { value: 'custom', label: '自定义' },
]

const form = ref<CronForm>(parseCron(model.value))
const preview = ref<number[]>([])
const previewErr = ref('')

// 表单 → 表达式；外部改写表达式（如切换任务）时再反向解析，避免两个 watch 互相触发死循环
watch(
  form,
  (f) => {
    const expr = buildCron(f)
    if (expr !== model.value) model.value = expr
  },
  { deep: true },
)
watch(model, (expr) => {
  if (expr !== buildCron(form.value)) form.value = parseCron(expr)
})

function setMode(mode: CronMode) {
  // 切到自定义时带上当前表达式，便于在此基础上修改
  form.value = { ...form.value, mode, expr: mode === 'custom' ? model.value : form.value.expr }
}

function toggleWeekday(k: string) {
  const w = form.value.weekdays
  form.value.weekdays = w.includes(k) ? w.filter((x) => x !== k) : [...w, k]
}

/** 时间输入框（HH:MM）与表单的时、分双向转换 */
function timeValue() {
  return `${String(form.value.hour).padStart(2, '0')}:${String(form.value.minute).padStart(2, '0')}`
}
function setTime(v: string) {
  const [h, m] = v.split(':').map(Number)
  if (Number.isFinite(h) && Number.isFinite(m)) Object.assign(form.value, { hour: h, minute: m })
}
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, Math.round(v) || lo))

let timer: number | undefined
watch(
  model,
  (expr) => {
    clearTimeout(timer)
    timer = window.setTimeout(async () => {
      try {
        preview.value = await api.previewCron(expr)
        previewErr.value = ''
      } catch (e) {
        preview.value = []
        previewErr.value = String(e)
      }
    }, 250)
  },
  { immediate: true },
)
</script>

<template>
  <div class="space-y-2">
    <div class="flex flex-wrap gap-1">
      <button
        v-for="m in modes"
        :key="m.value"
        type="button"
        class="rounded-md px-2.5 py-1 text-xs text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
        :class="{ '!bg-zinc-800 !text-zinc-50': form.mode === m.value }"
        @click="setMode(m.value)"
      >
        {{ m.label }}
      </button>
    </div>

    <div class="flex flex-wrap items-center gap-2 text-sm text-zinc-300">
      <template v-if="form.mode === 'weekly'">
        <span>星期</span>
        <button
          v-for="w in WEEKDAYS"
          :key="w.key"
          type="button"
          class="h-7 w-7 rounded-full text-xs"
          :class="form.weekdays.includes(w.key) ? 'bg-emerald-600 text-white' : 'bg-zinc-800 text-zinc-400 hover:text-zinc-100'"
          @click="toggleWeekday(w.key)"
        >
          {{ w.label }}
        </button>
      </template>
      <template v-if="form.mode === 'monthly'">
        <span>每月</span>
        <input
          type="number"
          min="1"
          max="31"
          class="input !w-16"
          :value="form.day"
          @change="form.day = clamp(+($event.target as HTMLInputElement).value, 1, 31)"
        />
        <span>日</span>
      </template>
      <template v-if="form.mode === 'daily' || form.mode === 'weekly' || form.mode === 'monthly'">
        <span>时间</span>
        <!-- 宽度按「上午/下午 hh:mm + 时钟图标」留足：WebView2 中 12 小时制带前缀，w-28 会截断分钟 -->
        <input
          type="time"
          class="input !w-auto min-w-36 shrink-0"
          :value="timeValue()"
          @change="setTime(($event.target as HTMLInputElement).value)"
        />
        <!-- <input type="time" class="input !w-28" :value="timeValue()" @change="setTime(($event.target as HTMLInputElement).value)" /> -->
      </template>
      <template v-if="form.mode === 'hourly'">
        <span>每</span>
        <input
          type="number"
          min="1"
          max="23"
          class="input !w-16"
          :value="form.every"
          @change="form.every = clamp(+($event.target as HTMLInputElement).value, 1, 23)"
        />
        <span>小时，第</span>
        <input
          type="number"
          min="0"
          max="59"
          class="input !w-16"
          :value="form.minute"
          @change="form.minute = clamp(+($event.target as HTMLInputElement).value, 0, 59)"
        />
        <span>分</span>
      </template>
      <template v-if="form.mode === 'minutely'">
        <span>每</span>
        <input
          type="number"
          min="1"
          max="59"
          class="input !w-16"
          :value="form.every"
          @change="form.every = clamp(+($event.target as HTMLInputElement).value, 1, 59)"
        />
        <span>分钟</span>
      </template>
      <template v-if="form.mode === 'custom'">
        <input v-model="form.expr" class="input font-mono" placeholder="分 时 日 月 周，如 30 8 * * Mon-Fri" />
      </template>
    </div>

    <div class="text-xs">
      <span class="font-mono text-zinc-500">{{ model }}</span>
      <span v-if="previewErr" class="ml-2 text-rose-400">{{ previewErr }}</span>
      <span v-else-if="preview.length" class="ml-2 text-zinc-500">
        接下来：{{ preview.slice(0, 3).map(fmtTime).join('，') }}
      </span>
    </div>
  </div>
</template>
