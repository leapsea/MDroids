<script setup lang="ts">
/**
 * @description 编排任务中单个步骤的参数编辑行。
 * 只负责本步参数与「失败后继续」开关；排序、删除、复制通过事件交给 TaskEditor 处理（Props Down, Emits Up）。
 * 点击 / 滑动坐标可在设备截图上拾取（ScreenPointPicker）。
 */
import { computed, ref } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import AppInput from './AppInput.vue'
import ActivityInput from './ActivityInput.vue'
import ScreenPointPicker from './ScreenPointPicker.vue'
import type { TaskStep } from '../api'
import { actionLabel, KEY_OPTIONS } from '../lib/task'

/** 步骤对象：参数字段直接在该对象上编辑，由父组件持有 */
const step = defineModel<TaskStep>('step', { required: true })
defineProps<{
  index: number
  total: number
  /** 任务目标中在线的设备（读取应用列表、截图取点用） */
  serials: string[]
  /** 最近一次测试中本步的结果 */
  result?: { ok: boolean; skipped: boolean; output: string; durationMs: number }
  /**
   * 独立模式：只编辑本步参数，隐藏序号、行为名、拖拽手柄、「失败继续」与排序 / 复制 / 删除按钮。
   * 用于设备页「执行命令」直接执行单个动作（行为类型由外部选择）。
   */
  standalone?: boolean
}>()
/** dragStart：在拖拽手柄上按下指针，由父组件的 usePointerSort 接管排序 */
const emit = defineEmits<{ remove: []; duplicate: []; move: [delta: number]; dragStart: [e: PointerEvent] }>()
// const emit = defineEmits<{ remove: []; duplicate: []; move: [delta: number]; dragHandle: [] }>()

const showPicker = ref(false)

/** 取点弹窗模式与已有坐标 */
const pickerMode = computed(() => (step.value.action.type === 'swipe' ? 'swipe' : 'tap'))
const initialPoints = computed(() => {
  const a = step.value.action
  if (a.type === 'tap') return [{ x: a.x, y: a.y }]
  if (a.type === 'swipe') return [{ x: a.x1, y: a.y1 }, { x: a.x2, y: a.y2 }]
  return []
})

/** 取点结果写回：tap 取第一个点，swipe 取起止两点 */
function onPick(pts: { x: number; y: number }[]) {
  const a = step.value.action
  if (a.type === 'tap' && pts[0]) Object.assign(a, { x: pts[0].x, y: pts[0].y })
  if (a.type === 'swipe' && pts.length === 2) Object.assign(a, { x1: pts[0].x, y1: pts[0].y, x2: pts[1].x, y2: pts[1].y })
}

async function pickApk() {
  const f = await open({ filters: [{ name: 'APK', extensions: ['apk'] }] })
  if (typeof f === 'string' && step.value.action.type === 'installApk') step.value.action.path = f
}
</script>

<template>
  <div
    :class="[
      standalone ? '' : 'rounded-md border bg-zinc-900/60 px-2 py-2',
      !standalone && result && !result.ok && !result.skipped ? 'border-rose-500/60' : 'border-zinc-800',
    ]"
  >
    <div class="flex items-center gap-2">
      <!-- 拖拽手柄：加大点击区域；touch-none 防止触控板 / 触屏把拖动当成滚动 -->
      <template v-if="!standalone">
        <span
          class="-my-1 flex cursor-grab touch-none items-center self-stretch rounded px-1.5 text-zinc-500 select-none hover:bg-zinc-800 hover:text-zinc-200 active:cursor-grabbing"
          title="拖动排序"
          @pointerdown="emit('dragStart', $event)"
          >⋮⋮</span
        >
        <span class="w-5 shrink-0 text-right text-xs text-zinc-500">{{ index + 1 }}</span>
        <span class="w-24 shrink-0 text-sm text-zinc-200">{{ actionLabel(step.action.type) }}</span>
      </template>

      <!-- 各行为的参数 -->
      <div class="flex min-w-0 flex-1 items-center gap-2">
        <AppInput
          v-if="step.action.type === 'launchApp' || step.action.type === 'stopApp'"
          v-model="step.action.package"
          :serials="serials"
        />
        <input
          v-else-if="step.action.type === 'shell'"
          v-model="step.action.command"
          class="input font-mono"
          placeholder="如 settings put system screen_brightness 128"
        />
        <template v-else-if="step.action.type === 'installApk'">
          <input v-model="step.action.path" class="input font-mono" placeholder="APK 路径" />
          <button class="btn-ghost shrink-0" @click="pickApk">选择</button>
        </template>
        <!-- 随机延迟：最小值～最大值，两者相同即固定延迟 -->
        <template v-else-if="step.action.type === 'delay'">
          <input
            v-model.number="step.action.minSecs"
            type="number"
            min="0.1"
            step="0.5"
            class="input !w-24"
            title="最小秒数"
            @change="step.action.type === 'delay' && step.action.maxSecs < step.action.minSecs && (step.action.maxSecs = step.action.minSecs)"
          />
          <span class="text-xs text-zinc-500">～</span>
          <input
            v-model.number="step.action.maxSecs"
            type="number"
            :min="step.action.minSecs"
            step="0.5"
            class="input !w-24"
            title="最大秒数"
          />
          <span class="shrink-0 text-xs text-zinc-500">秒，随机</span>
          <span v-if="step.action.maxSecs < step.action.minSecs" class="shrink-0 text-xs text-rose-400">最大值小于最小值</span>
        </template>
        <!--
        <template v-else-if="step.action.type === 'delay'">
          <input v-model.number="step.action.secs" type="number" min="0.1" step="0.5" class="input !w-28" />
          <span class="text-xs text-zinc-500">秒</span>
        </template>
        -->
        <template v-else-if="step.action.type === 'tap'">
          <span class="text-xs text-zinc-500">X</span>
          <input v-model.number="step.action.x" type="number" min="0" class="input !w-24" />
          <span class="text-xs text-zinc-500">Y</span>
          <input v-model.number="step.action.y" type="number" min="0" class="input !w-24" />
          <button class="btn-ghost shrink-0" :disabled="!serials.length" @click="showPicker = true">截图取点</button>
        </template>
        <template v-else-if="step.action.type === 'swipe'">
          <span class="shrink-0 font-mono text-xs text-zinc-400">
            ({{ step.action.x1 }}, {{ step.action.y1 }}) → ({{ step.action.x2 }}, {{ step.action.y2 }})
          </span>
          <input v-model.number="step.action.durationMs" type="number" min="1" class="input !w-24" title="滑动时长" />
          <span class="text-xs text-zinc-500">ms</span>
          <button class="btn-ghost shrink-0" :disabled="!serials.length" @click="showPicker = true">截图取点</button>
        </template>
        <select v-else-if="step.action.type === 'key'" v-model="step.action.key" class="input !w-36">
          <option v-for="k in KEY_OPTIONS" :key="k.value" :value="k.value">{{ k.label }}</option>
        </select>
        <input
          v-else-if="step.action.type === 'inputText'"
          v-model="step.action.text"
          class="input font-mono"
          placeholder="仅英文、数字与符号"
        />
        <template v-else-if="step.action.type === 'waitBoot'">
          <span class="text-xs text-zinc-500">超时</span>
          <input v-model.number="step.action.timeoutSecs" type="number" min="1" max="3600" class="input !w-24" />
          <span class="text-xs text-zinc-500">秒</span>
          <label class="flex shrink-0 items-center gap-1 text-xs text-zinc-400" title="除系统属性外，还要求桌面已处于前台">
            <input v-model="step.action.requireLauncher" type="checkbox" class="accent-emerald-500" />确认桌面
          </label>
        </template>
        <span v-else class="text-xs text-zinc-500">无参数</span>
      </div>

      <label v-if="!standalone" class="flex shrink-0 items-center gap-1 text-xs text-zinc-500" title="本步失败后仍执行后续步骤">
        <input v-model="step.continueOnError" type="checkbox" class="accent-emerald-500" />失败继续
      </label>
      <div v-if="!standalone" class="flex shrink-0 items-center">
        <button class="btn-icon" :disabled="index === 0" title="上移" @click="emit('move', -1)">↑</button>
        <button class="btn-icon" :disabled="index === total - 1" title="下移" @click="emit('move', 1)">↓</button>
        <button class="btn-icon" title="复制" @click="emit('duplicate')">⧉</button>
        <button class="btn-icon hover:!text-rose-400" title="删除" @click="emit('remove')">✕</button>
      </div>
    </div>

    <!-- 打开 App：可选入口 Activity（电视应用、无桌面图标的系统应用需要） -->
    <div v-if="step.action.type === 'launchApp'" class="mt-1.5 flex" :class="standalone ? '' : 'pl-[8.75rem]'">
      <ActivityInput
        :model-value="step.action.activity ?? ''"
        :package="step.action.package"
        :serials="serials"
        @update:model-value="(v) => step.action.type === 'launchApp' && (step.action.activity = v.trim() || undefined)"
      />
    </div>

    <!-- 测试结果 -->
    <div
      v-if="result"
      class="mt-1 pl-[8.75rem] text-xs break-all"
      :class="result.skipped ? 'text-zinc-500' : result.ok ? 'text-emerald-400' : 'text-rose-400'"
    >
      {{ result.skipped ? '— 已跳过' : `${result.ok ? '✓' : '✕'} ${(result.durationMs / 1000).toFixed(1)}s ${result.output}` }}
    </div>
  </div>

  <ScreenPointPicker
    v-if="showPicker"
    :serials="serials"
    :mode="pickerMode"
    :initial="initialPoints"
    @pick="onPick"
    @close="showPicker = false"
  />
</template>

