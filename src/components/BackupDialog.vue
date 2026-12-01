<script setup lang="ts">
import { onMounted, ref } from 'vue'
import Modal from './Modal.vue'
import RemoteDirPicker from './RemoteDirPicker.vue'
import { api } from '../api'
import { useBackup } from '../stores/backup'
import { useToast } from '../stores/toast'

const props = defineProps<{ serials: string[]; initialPaths?: string[] }>()
const emit = defineEmits<{ close: [] }>()
const toast = useToast()
const backup = useBackup()

const presets = [
  '/sdcard/DCIM',
  '/sdcard/Pictures',
  '/sdcard/Movies',
  '/sdcard/Download',
  '/sdcard/Documents',
  '/sdcard/Music',
]
const selected = ref<string[]>(
  props.initialPaths?.length ? [...props.initialPaths] : ['/sdcard/DCIM', '/sdcard/Pictures'],
)
const showPicker = ref(false)
const useAgent = ref(false)
const agentOk = ref(false)
const busy = ref(false)

onMounted(async () => {
  agentOk.value = await api.agentAvailable().catch(() => false)
})

/** 目录选择弹窗返回的路径并入已选列表（去重） */
function addPicked(paths: string[]) {
  for (const p of paths) if (!selected.value.includes(p)) selected.value.push(p)
}

async function start() {
  busy.value = true
  try {
    await backup.init()
    await api.startBackup(props.serials, selected.value, useAgent.value)
    toast.info(`已开始备份 ${props.serials.length} 台设备`)
    emit('close')
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Modal :title="`备份 ${serials.length} 台设备`" width="560px" @close="emit('close')">
    <div class="space-y-4">
      <div>
        <span class="label">备份目录</span>
        <div class="grid grid-cols-3 gap-2">
          <label v-for="p in presets" :key="p" class="flex items-center gap-2 text-sm">
            <input v-model="selected" type="checkbox" :value="p" class="accent-emerald-500" />
            <span class="font-mono text-xs">{{ p }}</span>
          </label>
        </div>
        <div class="mt-2 flex flex-wrap gap-1.5">
          <span
            v-for="p in selected.filter((x) => !presets.includes(x))"
            :key="p"
            class="badge cursor-pointer bg-zinc-800 font-mono text-zinc-300"
            @click="selected = selected.filter((x) => x !== p)"
            >{{ p }} ✕</span
          >
        </div>
        <button class="btn-ghost mt-2" @click="showPicker = true">浏览设备目录…</button>
      </div>
      <div>
        <span class="label">传输方式</span>
        <label class="flex items-start gap-2 text-sm">
          <input v-model="useAgent" type="radio" :value="false" class="mt-1 accent-emerald-500" />
          <span>adb 拉取<span class="block text-xs text-zinc-500">经 adb server，USB / WiFi 均可</span></span>
        </label>
        <label class="mt-2 flex items-start gap-2 text-sm" :class="{ 'opacity-40': !agentOk }">
          <input v-model="useAgent" type="radio" :value="true" :disabled="!agentOk" class="mt-1 accent-emerald-500" />
          <span
            >WiFi 加速（推送 agent）
            <span class="block text-xs text-zinc-500">
              手机需与电脑同一局域网；多设备并行时不经过 adb server。{{ agentOk ? '' : '未构建 mdroids-agent.jar' }}
            </span>
          </span>
        </label>
      </div>
      <p class="text-xs text-zinc-500">
        说明：以 shell 身份读取，只能备份共享存储等 shell 可读目录，非 root 设备无法读取应用私有数据。
      </p>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">取消</button>
      <button class="btn-primary" :disabled="busy || !selected.length" @click="start">开始备份</button>
    </template>
  </Modal>

  <RemoteDirPicker v-if="showPicker" :serials="serials" @pick="addPicked" @close="showPicker = false" />
</template>
