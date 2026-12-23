<script setup lang="ts">
/**
 * 页头：标题 + 副标题，右侧为页面操作（默认插槽），最右固定为全局下载中心入口。
 */
import DownloadCenter from './DownloadCenter.vue'

defineProps<{ title: string; sub?: string }>()
</script>

<template>
  <!--
    层级 z-30：sticky + z-index 会形成独立层叠上下文，页头内的下载中心弹层再高也只在页头内部生效。
    页面内容里的 sticky 表头为 z-10，页头须高于它，弹层才不会被表头盖住；同时低于 Modal（z-40）与提示（z-50）。
    原为 z-10，与表头同级时后出现的表头会画在弹层上面。
  -->
  <header
    class="sticky top-0 z-30 flex items-center gap-3 border-b border-zinc-800 bg-zinc-950/90 px-6 py-3.5 backdrop-blur"
  >
    <div class="min-w-0">
      <h1 class="text-base font-semibold text-zinc-50">{{ title }}</h1>
      <p v-if="sub" class="truncate text-xs text-zinc-500">{{ sub }}</p>
    </div>
    <div class="ml-auto flex items-center gap-2"><slot /></div>
    <div class="flex items-center border-l border-zinc-800 pl-3"><DownloadCenter /></div>
  </header>
</template>
