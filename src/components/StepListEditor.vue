<script setup lang="ts">
/**
 * @description 步骤列表编辑器：添加（按分组的行为菜单）、拖拽 / 上下移动排序、复制、删除，以及常见编排风险提示。
 * 从 TaskEditor 中抽取，供定时任务编辑与设备页「执行命令 → 执行步骤」共用。
 * 步骤数组由父组件持有（v-model:steps），本组件原地增删改；单步参数编辑交给 TaskStepEditor。
 */
import { computed, ref } from 'vue'
import TaskStepEditor from './TaskStepEditor.vue'
import type { StepResult, TaskAction, TaskStep } from '../api'
import { usePointerSort } from '../composables/usePointerSort'
import { ACTION_TYPES, defaultAction, newStep, stepId, type ActionGroup } from '../lib/task'

const steps = defineModel<TaskStep[]>('steps', { required: true })
defineProps<{
  /** 在线设备：读取应用列表、截图取点用 */
  serials: string[]
  /** 最近一次执行的逐步结果，按下标显示在对应步骤下方 */
  results?: StepResult[]
}>()

/** 添加步骤菜单：按分组展示行为目录 */
const showAddMenu = ref(false)
/**
 * 菜单挂到 body（Teleport）并按按钮位置固定定位，避免被弹窗的滚动区域裁剪；
 * 按钮下方空间够就向下弹出，否则向上；水平方向不超出窗口。
 */
const MENU_W = 560
const MENU_H_EST = 220
const addButton = ref<HTMLElement | null>(null)
const menuPos = ref<{ left: number; top?: number; bottom?: number }>({ left: 0 })
function toggleAddMenu() {
  if (showAddMenu.value) {
    showAddMenu.value = false
    return
  }
  const r = addButton.value!.getBoundingClientRect()
  const left = Math.max(8, Math.min(r.left, window.innerWidth - MENU_W - 8))
  menuPos.value =
    window.innerHeight - r.bottom >= MENU_H_EST + 8
      ? { left, top: r.bottom + 4 }
      : { left, bottom: window.innerHeight - r.top + 4 }
  showAddMenu.value = true
}
const addMenuGroups = computed(() => {
  const groupsMap = new Map<ActionGroup, typeof ACTION_TYPES>()
  for (const a of ACTION_TYPES) groupsMap.set(a.group, [...(groupsMap.get(a.group) ?? []), a])
  return [...groupsMap.entries()]
})

function addStep(type: TaskAction['type']) {
  steps.value.push(newStep(defaultAction(type)))
  showAddMenu.value = false
}

function removeStep(i: number) {
  steps.value.splice(i, 1)
}

/** 复制步骤：深拷贝参数并生成新 id，插入到原步骤之后 */
function duplicateStep(i: number) {
  const src = steps.value[i]
  steps.value.splice(i + 1, 0, { ...JSON.parse(JSON.stringify(src)), id: stepId() })
}

/** 将步骤从 from 移到 to（上下移动与拖拽共用） */
function moveStep(from: number, to: number) {
  const list = steps.value
  if (to < 0 || to >= list.length || from === to) return
  const [s] = list.splice(from, 1)
  list.splice(to, 0, s)
}

/**
 * 拖拽排序：基于 Pointer 事件（usePointerSort），在 Windows WebView2 下同样可用。
 * 拖动手柄时显示插入线，松开后移动到插入位置；靠近容器上下边缘时自动滚动。
 */
const stepList = ref<HTMLElement | null>(null)
const sort = usePointerSort(stepList, moveStep)

/** 「关机」之后的步骤必然失败，给出提示 */
const afterShutdownWarning = computed(() => {
  const i = steps.value.findIndex((s) => s.action.type === 'shutdown')
  return i >= 0 && i < steps.value.length - 1
})
/** 「重启」后紧跟非「等待开机」步骤时提示 */
const rebootWithoutWait = computed(() =>
  steps.value.some(
    (s, i) => s.action.type === 'reboot' && i < steps.value.length - 1 && steps.value[i + 1].action.type !== 'waitBoot',
  ),
)
</script>

<template>
  <div>
    <div ref="stepList" class="space-y-1.5">
      <div
        v-for="(s, i) in steps"
        :key="s.id"
        data-sort-item
        class="relative"
        :class="{ 'opacity-40': sort.dragging.value === i }"
      >
        <!-- 插入线：插到本行之前；最后一行额外显示「插到末尾」 -->
        <div v-if="sort.dropSlot.value === i" class="pointer-events-none absolute inset-x-0 -top-[5px] h-0.5 rounded bg-emerald-500" />
        <div
          v-if="sort.dropSlot.value === steps.length && i === steps.length - 1"
          class="pointer-events-none absolute inset-x-0 -bottom-[5px] h-0.5 rounded bg-emerald-500"
        />
        <TaskStepEditor
          v-model:step="steps[i]"
          :index="i"
          :total="steps.length"
          :serials="serials"
          :result="results?.[i]"
          @drag-start="(e) => sort.start(i, e)"
          @move="(d) => moveStep(i, i + d)"
          @duplicate="duplicateStep(i)"
          @remove="removeStep(i)"
        />
      </div>
      <div v-if="!steps.length" class="rounded-md border border-dashed border-zinc-700 py-4 text-center text-xs text-zinc-500">
        还没有步骤，点击下方「添加步骤」
      </div>
    </div>
    <div class="mt-2">
      <button
        ref="addButton"
        class="btn-ghost !py-1 text-xs focus-visible:ring-1 focus-visible:ring-emerald-500 focus-visible:outline-none"
        @click="toggleAddMenu"
      >
        ＋ 添加步骤
      </button>
      <Teleport to="body">
        <!-- 添加菜单：按分组列出行为，点击外部关闭；z 值高于 Modal（z-40） -->
        <div v-if="showAddMenu" class="fixed inset-0 z-[55]" @click="showAddMenu = false" />
        <div
          v-if="showAddMenu"
          class="fixed z-[56] grid max-w-[calc(100vw-16px)] grid-cols-4 gap-3 rounded-lg border border-zinc-700 bg-zinc-900 p-3 shadow-2xl"
          :style="{
            width: `${MENU_W}px`,
            left: `${menuPos.left}px`,
            top: menuPos.top !== undefined ? `${menuPos.top}px` : undefined,
            bottom: menuPos.bottom !== undefined ? `${menuPos.bottom}px` : undefined,
          }"
        >
          <div v-for="[g, items] in addMenuGroups" :key="g">
            <div class="mb-1 text-xs text-zinc-500">{{ g }}</div>
            <button
              v-for="a in items"
              :key="a.value"
              class="block w-full rounded px-2 py-1 text-left text-sm text-zinc-200 hover:bg-zinc-800 focus-visible:bg-zinc-800 focus-visible:outline-none active:bg-zinc-700"
              :title="a.hint"
              @click="addStep(a.value)"
            >
              {{ a.label }}
            </button>
          </div>
        </div>
      </Teleport>
    </div>
    <div v-if="afterShutdownWarning" class="mt-1.5 text-xs text-amber-400">「关机」之后的步骤会因设备离线而失败</div>
    <div v-if="rebootWithoutWait" class="mt-1.5 text-xs text-amber-400">
      建议在「重启」后添加「等待开机完成」，否则后续步骤可能在设备未就绪时执行
    </div>
  </div>
</template>
