<script setup lang="ts">
/**
 * 带进度的按钮：用于导出等耗时操作，外观（btn-ghost 等）由调用方通过 class 指定。
 * - loading 且有 progress：灰层 + 填充条 + 百分比；
 * - loading 但 progress 为 null：灰层 + 转圈；
 * - done：短暂显示对勾，由调用方控制停留时间。
 * 各状态都叠在原文字之上，按钮宽度不变，所在行不会抖动。
 */
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    loading?: boolean
    /** 完成比例 0–1；null 表示拿不到进度 */
    progress?: number | null
    done?: boolean
    disabled?: boolean
  }>(),
  { progress: null },
)

/** 向下取整，避免尚未完成就显示 100% */
const percent = computed(() =>
  props.progress === null ? null : Math.floor(Math.min(1, Math.max(0, props.progress)) * 100),
)
</script>

<template>
  <!-- 进行中同样是 disabled，但不套用整体半透明，否则百分比看不清；变灰由灰层负责 -->
  <button
    type="button"
    class="relative overflow-hidden focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none active:opacity-80"
    :class="{ '!cursor-progress !opacity-100': loading }"
    :disabled="disabled || loading"
    :aria-busy="loading"
  >
    <span class="inline-flex items-center gap-1.5" :class="{ 'opacity-0': loading || done }"><slot /></span>

    <span v-if="loading" class="absolute inset-0 flex items-center justify-center bg-zinc-700 text-zinc-300">
      <template v-if="percent !== null">
        <span
          class="absolute inset-y-0 left-0 bg-emerald-500/40 transition-[width] duration-150"
          :style="{ width: `${percent}%` }"
        />
        <span class="relative tabular-nums">{{ percent }}%</span>
      </template>
      <svg v-else class="size-3.5 animate-spin" viewBox="0 0 16 16" fill="none" role="img" aria-label="处理中">
        <circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="2" opacity="0.25" />
        <path d="M14 8a6 6 0 0 0-6-6" stroke="currentColor" stroke-width="2" stroke-linecap="round" />
      </svg>
    </span>

    <span v-else-if="done" class="absolute inset-0 flex items-center justify-center text-emerald-400">
      <svg class="size-3.5" viewBox="0 0 16 16" fill="none" role="img" aria-label="已完成">
        <path d="M3 8.5l3.5 3.5L13 4.5" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </span>
  </button>
</template>
