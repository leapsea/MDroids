<script setup lang="ts">
/**
 * 右键菜单：在指针位置弹出，点击菜单外、按 Esc、滚动或缩放窗口时关闭。
 * 菜单项由调用方传入；超出视口右侧或底部时向内收拢。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'

export interface MenuItem {
  label: string
  danger?: boolean
  disabled?: boolean
  run: (ev: MouseEvent) => void
}

const props = defineProps<{ x: number; y: number; items: MenuItem[] }>()
const emit = defineEmits<{ close: [] }>()

const menu = ref<HTMLElement | null>(null)
const size = ref({ width: 0, height: 0 })

/** 与视口边缘保留的间距 */
const GAP = 8
const position = computed(() => ({
  left: `${Math.max(GAP, Math.min(props.x, window.innerWidth - size.value.width - GAP))}px`,
  top: `${Math.max(GAP, Math.min(props.y, window.innerHeight - size.value.height - GAP))}px`,
}))

const close = () => emit('close')
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') close()
}
/** 先执行后关闭：run 需要读取菜单项的屏幕位置作为动画起点 */
function pick(item: MenuItem, ev: MouseEvent) {
  item.run(ev)
  close()
}

onMounted(() => {
  size.value = { width: menu.value!.offsetWidth, height: menu.value!.offsetHeight }
  menu.value!.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus()
  window.addEventListener('keydown', onKey)
  window.addEventListener('resize', close)
  window.addEventListener('scroll', close, true)
})
onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('resize', close)
  window.removeEventListener('scroll', close, true)
})
</script>

<template>
  <Teleport to="body">
    <div class="fixed inset-0 z-40" @mousedown="close" @contextmenu.prevent="close" />
    <div
      ref="menu"
      role="menu"
      class="fixed z-50 min-w-36 rounded-lg border border-zinc-700 bg-zinc-900 py-1 text-sm shadow-2xl"
      :style="position"
      @contextmenu.prevent
    >
      <button
        v-for="item in items"
        :key="item.label"
        type="button"
        role="menuitem"
        class="block w-full px-3 py-1.5 text-left hover:bg-zinc-800 focus-visible:bg-zinc-800 focus-visible:outline-none active:bg-zinc-700 disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent"
        :class="item.danger ? 'text-rose-400' : 'text-zinc-200'"
        :disabled="item.disabled"
        @click="pick(item, $event)"
      >
        {{ item.label }}
      </button>
    </div>
  </Teleport>
</template>
