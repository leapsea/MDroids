<script setup lang="ts">
/**
 * @description 截图取点弹窗：截取设备原分辨率屏幕，在图上点击确定坐标。
 * - tap 模式：点一次得到 (x, y)；
 * - swipe 模式：依次点击起点、终点。
 * 坐标换算：图片按原始像素加载，显示尺寸与原图成比例，
 * 设备坐标 = (点击位置 - 图片左上角) / 显示宽度 × naturalWidth，与 `input tap` 的坐标空间一致（当前屏幕方向的物理像素）。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import Modal from './Modal.vue'
import { api, errText } from '../api'
import { useDevices } from '../stores/devices'
import { deviceName } from '../lib/format'

type Point = { x: number; y: number }

const props = defineProps<{
  /** 可选的截图设备（任务目标中在线的设备） */
  serials: string[]
  mode: 'tap' | 'swipe'
  /** 已有坐标：打开时标注在图上 */
  initial?: Point[]
}>()
const emit = defineEmits<{ close: []; pick: [points: Point[]] }>()
const devices = useDevices()

const serial = ref(props.serials[0] ?? '')
const imgUrl = ref('')
const natural = ref({ w: 0, h: 0 })
const loading = ref(false)
const error = ref('')
/** 已选的点；swipe 模式最多两个 */
const points = ref<Point[]>([...(props.initial ?? [])].filter((p) => p.x > 0 || p.y > 0))
const imgEl = ref<HTMLImageElement | null>(null)

const need = computed(() => (props.mode === 'tap' ? 1 : 2))
const tip = computed(() => {
  if (props.mode === 'tap') return '点击图片选择位置'
  return points.value.length === 1 ? '再点击滑动终点' : '点击滑动起点'
})

/** 截图：后端返回 PNG 二进制，转成 Blob URL 显示；旧 URL 及时释放避免内存泄露 */
async function capture() {
  if (!serial.value) return
  loading.value = true
  error.value = ''
  try {
    const buf = await api.captureScreen(serial.value)
    const url = URL.createObjectURL(new Blob([buf], { type: 'image/png' }))
    if (imgUrl.value) URL.revokeObjectURL(imgUrl.value)
    imgUrl.value = url
  } catch (e) {
    error.value = errText(e)
  } finally {
    loading.value = false
  }
}

function onLoad() {
  const el = imgEl.value
  if (el) natural.value = { w: el.naturalWidth, h: el.naturalHeight }
}

/** 显示坐标 → 设备像素坐标 */
function onClick(e: MouseEvent) {
  const el = imgEl.value
  if (!el || !natural.value.w) return
  const rect = el.getBoundingClientRect()
  const x = Math.round(((e.clientX - rect.left) / rect.width) * natural.value.w)
  const y = Math.round(((e.clientY - rect.top) / rect.height) * natural.value.h)
  const p = { x: clamp(x, 0, natural.value.w - 1), y: clamp(y, 0, natural.value.h - 1) }
  // 已选满时重新开始
  points.value = points.value.length >= need.value ? [p] : [...points.value, p]
}

function clamp(v: number, min: number, max: number) {
  return Math.min(Math.max(v, min), max)
}

/** 标记位置（百分比，随图片缩放） */
function markerStyle(p: Point) {
  if (!natural.value.w) return { display: 'none' }
  return { left: `${(p.x / natural.value.w) * 100}%`, top: `${(p.y / natural.value.h) * 100}%` }
}

function confirm() {
  emit('pick', points.value)
  emit('close')
}

onMounted(capture)
onUnmounted(() => imgUrl.value && URL.revokeObjectURL(imgUrl.value))
</script>

<template>
  <Modal :title="mode === 'tap' ? '选择点击位置' : '选择滑动起止点'" width="760px" @close="emit('close')">
    <div class="space-y-3">
      <div class="flex items-center gap-2">
        <select v-model="serial" class="input !w-56" :disabled="loading" @change="capture">
          <option v-for="s in serials" :key="s" :value="s">{{ deviceName(devices.bySerial(s)!) }}</option>
        </select>
        <button class="btn-ghost" :disabled="loading || !serial" @click="capture">
          {{ loading ? '截图中…' : '重新截图' }}
        </button>
        <span class="ml-auto text-xs text-zinc-500">
          <template v-if="natural.w">分辨率 {{ natural.w }}×{{ natural.h }} · </template>{{ tip }}
        </span>
      </div>
      <div v-if="!serials.length" class="py-10 text-center text-sm text-zinc-500">目标设备都不在线，无法截图</div>
      <div v-else-if="error" class="py-10 text-center text-sm break-all text-rose-400">截图失败：{{ error }}</div>
      <div v-else class="flex justify-center rounded bg-zinc-950 p-2">
        <div v-if="imgUrl" class="relative inline-block">
          <img
            ref="imgEl"
            :src="imgUrl"
            class="block max-h-[60vh] max-w-full cursor-crosshair select-none"
            draggable="false"
            alt="设备截图"
            @load="onLoad"
            @click="onClick"
          />
          <!-- 选点标记：起点绿色、终点橙色 -->
          <span
            v-for="(p, i) in points"
            :key="`${i}-${p.x}-${p.y}`"
            class="pointer-events-none absolute size-4 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow"
            :class="i === 0 ? 'bg-emerald-500' : 'bg-amber-500'"
            :style="markerStyle(p)"
          />
        </div>
        <div v-else class="py-16 text-sm text-zinc-500">{{ loading ? '正在截图…' : '' }}</div>
      </div>
      <div class="flex items-center gap-3 text-xs text-zinc-400">
        <span v-for="(p, i) in points" :key="i">{{ mode === 'swipe' ? (i ? '终点' : '起点') : '坐标' }} ({{ p.x }}, {{ p.y }})</span>
        <span class="ml-auto text-zinc-500">坐标按所选设备分辨率与当前屏幕方向计算，分辨率不同的设备会有偏移</span>
      </div>
    </div>
    <template #footer>
      <button class="btn-ghost" @click="emit('close')">取消</button>
      <button class="btn-primary" :disabled="points.length < need" @click="confirm">确定</button>
    </template>
  </Modal>
</template>
