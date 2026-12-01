<script setup lang="ts">
defineProps<{ title: string; width?: string }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <div class="fixed inset-0 z-40 flex items-center justify-center bg-black/60 p-6" @mousedown.self="emit('close')">
    <div class="card max-h-full overflow-auto bg-zinc-900 p-5 shadow-2xl" :style="{ width: width ?? '480px' }">
      <div class="mb-4 flex items-center justify-between">
        <h3 class="text-base font-semibold text-zinc-50">{{ title }}</h3>
        <button class="text-zinc-500 hover:text-zinc-200" @click="emit('close')">✕</button>
      </div>
      <slot />
      <div v-if="$slots.footer" class="mt-5 flex justify-end gap-2">
        <slot name="footer" />
      </div>
    </div>
  </div>
</template>
