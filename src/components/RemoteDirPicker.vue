<script setup lang="ts">
/**
 * 手机端目录选择弹窗：逐级浏览设备目录并勾选，替代手动输入路径。
 * 多台设备时可切换用于浏览的设备（各设备目录结构通常一致）。
 */
import { computed, onMounted, ref } from 'vue'
import Modal from './Modal.vue'
import { api, type RemoteEntry } from '../api'
import { useDevices } from '../stores/devices'
import { useToast } from '../stores/toast'
import { deviceName } from '../lib/format'
import { QUICK_DIRS, crumbsOf, joinPath, parentPath } from '../lib/remotePath'

const props = defineProps<{ serials: string[]; initialPath?: string }>()
const emit = defineEmits<{ close: []; pick: [paths: string[]] }>()
const devices = useDevices()
const toast = useToast()

const serial = ref(props.serials[0])
const path = ref(props.initialPath ?? '/sdcard')
const dirs = ref<RemoteEntry[]>([])
const loading = ref(false)
const picked = ref<string[]>([])

const crumbs = computed(() => crumbsOf(path.value))

async function load(p = path.value) {
  loading.value = true
  try {
    // 只展示目录（含指向目录的链接）
    dirs.value = (await api.listDir(serial.value, p)).filter((e) => e.isDir)
    path.value = p
  } catch (e) {
    toast.err(e)
  } finally {
    loading.value = false
  }
}

function togglePick(p: string) {
  picked.value = picked.value.includes(p) ? picked.value.filter((x) => x !== p) : [...picked.value, p]
}

function confirm() {
  // 未勾选任何子目录时，选择当前所在目录
  emit('pick', picked.value.length ? picked.value : [path.value])
  emit('close')
}

onMounted(() => load())
</script>

<template>
  <Modal title="选择设备目录" width="560px" @close="emit('close')">
    <div class="space-y-3">
      <select v-if="serials.length > 1" v-model="serial" class="input" @change="load()">
        <option v-for="s in serials" :key="s" :value="s">
          浏览：{{ devices.bySerial(s) ? deviceName(devices.bySerial(s)!) : s }}
        </option>
      </select>

      <div class="flex flex-wrap gap-1.5">
        <button
          v-for="q in QUICK_DIRS"
          :key="q.path"
          class="badge bg-zinc-800 text-zinc-300 hover:bg-zinc-700"
          :class="{ '!bg-emerald-900 !text-emerald-300': path === q.path }"
          @click="load(q.path)"
        >
          {{ q.label }}
        </button>
      </div>

      <div class="flex items-center gap-2">
        <button class="btn-ghost !px-2" :disabled="path === '/' || loading" @click="load(parentPath(path))">↑</button>
        <div class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto text-sm">
          <template v-for="(c, i) in crumbs" :key="c.path">
            <span v-if="i > 1" class="text-zinc-600">/</span>
            <button class="rounded px-1.5 py-0.5 whitespace-nowrap text-zinc-300 hover:bg-zinc-800" @click="load(c.path)">
              {{ c.name }}
            </button>
          </template>
        </div>
      </div>

      <div class="card h-72 overflow-auto">
        <div v-if="loading" class="py-10 text-center text-sm text-zinc-500">加载中…</div>
        <div v-else-if="!dirs.length" class="py-10 text-center text-sm text-zinc-500">没有子目录或无权限读取</div>
        <div
          v-for="d in dirs"
          v-else
          :key="d.name"
          class="flex items-center gap-2 border-b border-zinc-800/60 px-3 py-1.5 text-sm hover:bg-zinc-800/50"
        >
          <input
            type="checkbox"
            class="accent-emerald-500"
            :checked="picked.includes(joinPath(path, d.name))"
            @change="togglePick(joinPath(path, d.name))"
          />
          <button class="flex-1 truncate text-left text-sky-300 hover:underline" @click="load(joinPath(path, d.name))">
            ▸ {{ d.name }}
          </button>
        </div>
      </div>

      <div class="min-h-5 text-xs text-zinc-500">
        <template v-if="picked.length">已勾选 {{ picked.length }} 个：<span class="font-mono">{{ picked.join('、') }}</span></template>
        <template v-else>未勾选时选择当前目录 <span class="font-mono">{{ path }}</span></template>
      </div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">取消</button>
      <button class="btn-primary" :disabled="loading" @click="confirm">
        {{ picked.length ? `添加 ${picked.length} 个目录` : '选择当前目录' }}
      </button>
    </template>
  </Modal>
</template>
