<script setup lang="ts">
/**
 * 无线调试配对弹窗。两种来源：
 * - 连接失败回退：Android 11+ 无线调试只接受配对过的电脑，未配对时 adb connect 会被手机静默拒绝
 *   （手机端无任何提示），此时引导用户在手机上打开配对码，并在配对成功后自动重试连接；
 * - 设备发现页点击「等待配对」条目或手动配对。
 * 手机打开配对码后会广播配对服务，这里按 IP 自动识别配对端口，用户通常只需输入 6 位配对码。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import Modal from './Modal.vue'
import { api } from '../api'
import { useToast } from '../stores/toast'

const props = defineProps<{
  /** 设备 IP；为空时由用户填写完整配对地址 */
  host?: string
  /** 已知的配对端口（从「等待配对」条目打开时） */
  pairPort?: number
  /** 配对成功后要重新连接的地址（连接失败回退时传入） */
  connectAddr?: string
}>()
const emit = defineEmits<{ close: []; done: [] }>()
const toast = useToast()

const port = ref(props.pairPort ? String(props.pairPort) : '')
const manualAddr = ref('')
const code = ref('')
const detected = ref(!!props.pairPort)
const busy = ref(false)
const step = ref('')
let timer: number | undefined

const addr = computed(() => (props.host ? `${props.host}:${port.value.trim()}` : manualAddr.value.trim()))
const ready = computed(() => code.value.trim().length === 6 && (props.host ? /^\d+$/.test(port.value.trim()) : addr.value.includes(':')))

/** 轮询发现结果，找到同一 IP 的配对服务后自动填入端口 */
async function detect() {
  if (!props.host || detected.value) return
  try {
    const p = (await api.listDiscovered()).find((d) => d.kind === 'pairing' && d.host === props.host)
    if (p) {
      port.value = String(p.port)
      detected.value = true
    }
  } catch {
    /* 发现失败不影响手动填写 */
  }
}

async function pair() {
  busy.value = true
  try {
    step.value = '正在配对…'
    await api.pairDevice(addr.value, code.value.trim())
    if (props.connectAddr) {
      // 配对后 adb 往往会自动连上；未连上时稍等重试几次
      step.value = '配对成功，正在连接…'
      let last: unknown = null
      for (let i = 0; i < 4; i++) {
        try {
          await api.connectDevice(props.connectAddr)
          last = null
          break
        } catch (e) {
          last = e
          await new Promise((r) => setTimeout(r, 1500))
        }
      }
      if (last) throw new Error(`配对成功，但连接 ${props.connectAddr} 仍失败：${String(last)}`)
      toast.ok(`已配对并连接 ${props.connectAddr}`)
    } else {
      toast.ok('配对成功，adb 将自动连接该设备')
    }
    emit('done')
    emit('close')
  } catch (e) {
    toast.err(e)
  } finally {
    busy.value = false
    step.value = ''
  }
}

onMounted(() => {
  detect()
  timer = window.setInterval(detect, 2000)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <Modal title="配对设备" width="500px" @close="emit('close')">
    <div class="space-y-3 text-sm">
      <div v-if="connectAddr" class="rounded-md border border-amber-800 bg-amber-950 px-3 py-2 text-xs text-amber-300">
        连接 <span class="font-mono">{{ connectAddr }}</span> 失败：这台电脑可能尚未与该设备配对（无线调试会静默拒绝未配对的电脑，手机上不会有提示）。
      </div>
      <!-- 序号单独成列：与弹窗其他内容左边缘对齐，换行文字悬挂在序号右侧 -->
      <ol class="space-y-1 text-xs text-zinc-400">
        <li class="flex gap-1.5">
          <span class="shrink-0">1.</span>
          <span>手机进入「开发者选项 → 无线调试」，点「<b class="text-zinc-200">使用配对码配对设备</b>」，保持弹窗打开</span>
        </li>
        <li class="flex gap-1.5">
          <span class="shrink-0">2.</span>
          <span>输入手机上显示的 6 位配对码<template v-if="host">；配对端口会自动识别</template></span>
        </li>
      </ol>

      <div v-if="host">
        <span class="label">配对地址</span>
        <div class="flex items-center gap-2">
          <span class="font-mono text-zinc-300">{{ host }} :</span>
          <input v-model="port" class="input !w-28 font-mono" placeholder="端口" @input="detected = false" />
          <span v-if="detected" class="text-xs text-emerald-400">✓ 已检测到配对服务</span>
          <span v-else class="text-xs text-zinc-500">等待手机打开配对码…</span>
        </div>
      </div>
      <div v-else>
        <span class="label">配对地址（手机配对弹窗中显示的 IP:端口）</span>
        <input v-model="manualAddr" class="input font-mono" placeholder="192.168.1.20:37123" />
      </div>

      <div>
        <span class="label">配对码</span>
        <input
          v-model="code"
          class="input font-mono tracking-widest"
          maxlength="6"
          inputmode="numeric"
          placeholder="123456"
          autofocus
          @keyup.enter="ready && !busy && pair()"
        />
      </div>
      <div v-if="step" class="text-xs text-zinc-400">{{ step }}</div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">取消</button>
      <button class="btn-primary" :disabled="!ready || busy" @click="pair">
        {{ connectAddr ? '配对并连接' : '配对' }}
      </button>
    </template>
  </Modal>
</template>
