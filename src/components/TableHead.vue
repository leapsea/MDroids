<script setup lang="ts" generic="T">
/**
 * 可排序、可调整列宽的表头：输出 <colgroup> + <thead>，放在 <table class="grid-table"> 内使用。
 * 表格需配合 table-layout: fixed（见 style.css 的 grid-table）与 :style="t.style"；
 * 每列宽度由 useTable 按容器宽度计算，始终铺满容器；表头吸顶，列表在容器内滚动时保持可见。
 * 单元格内容可通过同名插槽自定义（如全选复选框）。
 */
import { onBeforeUnmount, onMounted, ref } from 'vue'
import type { TableState } from '../composables/useTable'

const props = defineProps<{ table: TableState<T> }>()

// 监听表格容器宽度，供列宽按容器缩放；挂载时同步测量一次，避免首帧出现滚动条
const colgroup = ref<HTMLElement | null>(null)
let observer: ResizeObserver | null = null
onMounted(() => {
  const container = colgroup.value?.closest('table')?.parentElement
  if (!container) return
  // 用 clientWidth 而非 contentRect：容器带边框时 clientWidth 才是表格可用宽度
  const measure = () => (props.table.containerWidth = container.clientWidth)
  measure()
  observer = new ResizeObserver(measure)
  observer.observe(container)
})
onBeforeUnmount(() => observer?.disconnect())
</script>

<template>
  <colgroup ref="colgroup">
    <col v-for="c in table.cols" :key="c.key" :style="{ width: `${table.widthOf(c)}px` }" />
  </colgroup>
  <thead>
    <tr>
      <th
        v-for="c in table.cols"
        :key="c.key"
        class="group/th sticky top-0 z-10 bg-zinc-900 select-none"
        :class="[c.align === 'right' ? 'text-right' : '', c.sort ? 'cursor-pointer hover:text-zinc-200' : '']"
        :aria-sort="
          table.sortKey === c.key ? (table.sortDir === 'asc' ? 'ascending' : 'descending') : undefined
        "
        @click="table.toggleSort(c)"
      >
        <slot :name="c.key" :column="c">
          <span class="inline-flex items-center gap-1" :class="c.align === 'right' ? 'flex-row-reverse' : ''">
            {{ c.label }}
            <span
              v-if="c.sort"
              class="text-[10px]"
              :class="table.sortKey === c.key ? 'text-emerald-400' : 'text-zinc-600 opacity-0 group-hover/th:opacity-100'"
              >{{ table.sortKey === c.key && table.sortDir === 'desc' ? '▼' : '▲' }}</span
            >
          </span>
        </slot>
        <!-- 列宽拖动条：拖动调整，双击恢复默认 -->
        <span
          v-if="!c.fixed"
          class="absolute top-0 right-0 z-10 h-full w-1.5 cursor-col-resize after:absolute after:top-1/4 after:right-0 after:h-1/2 after:w-px after:bg-zinc-700 hover:after:bg-emerald-500"
          title="拖动调整列宽，双击恢复默认"
          @pointerdown="table.startResize($event, c)"
          @click.stop
          @dblclick.stop="table.resetWidth(c)"
        />
      </th>
    </tr>
  </thead>
</template>
