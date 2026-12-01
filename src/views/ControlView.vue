<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { Channel } from '@tauri-apps/api/core'
import { getCurrentWindow, LogicalSize } from '@tauri-apps/api/window'
import { api, errText, type ControlMsg, type SessionInfo } from '../api'
import { ScrcpyPlayer } from '../lib/scrcpy/player'
import { DOM_KEY_MAP, KEY } from '../lib/scrcpy/keys'
import { useFullscreenToolbar } from '../composables/useFullscreenToolbar'
import { useHoldKey } from '../composables/useHoldKey'

const route = useRoute()
const serial = computed(() => decodeURIComponent(route.params.serial as string))
const canvas = ref<HTMLCanvasElement | null>(null)
const status = ref<'connecting' | 'playing' | 'ended' | 'error'>('connecting')
const error = ref('')
const session = ref<SessionInfo | null>(null)
const size = ref({ w: 0, h: 0 })
const screenOn = ref(true)

/**
 * 前端启动耗时：performance.now() 以本窗口开始导航为 0，覆盖「窗口创建与页面加载」这段后端日志看不到的时间。
 * 输出到投屏窗口的 DevTools 控制台，前缀与后端日志一致（scrcpy 启动）。
 */
function logTiming(stage: string) {
  console.info(`scrcpy 启动[${serial.value}] 前端 ${stage}: ${Math.round(performance.now())} ms（自窗口开始加载）`)
}

let player: ScrcpyPlayer | null = null
let pressed = false
let stopped = false

// 全屏时工具栏浮在右侧自动隐藏，鼠标移到右边缘唤出；拖动触摸中不唤出
const toolbar = useFullscreenToolbar(() => pressed)

async function send(msg: ControlMsg) {
  if (!session.value) return
  await api.scrcpyControl(session.value.id, msg).catch(() => {})
}

/** 可长按的工具栏按键（电源键）；投屏中断时按钮会被禁用、收不到抬起事件，需主动松开 */
const holdKey = useHoldKey((action, keycode) => send({ type: 'key', action, keycode, repeat: 0, metastate: 0 }))
watch(status, (s) => s !== 'playing' && holdKey.release())

function pressKey(keycode: number) {
  send({ type: 'key', action: 0, keycode, repeat: 0, metastate: 0 })
  send({ type: 'key', action: 1, keycode, repeat: 0, metastate: 0 })
}

/** 指针坐标 → 设备视频坐标（canvas 以 object-contain 缩放显示） */
function toDevice(e: PointerEvent | WheelEvent) {
  const c = canvas.value!
  const rect = c.getBoundingClientRect()
  const { w, h } = size.value
  const scale = Math.min(rect.width / w, rect.height / h)
  const dw = w * scale
  const dh = h * scale
  const ox = rect.left + (rect.width - dw) / 2
  const oy = rect.top + (rect.height - dh) / 2
  const x = Math.round((e.clientX - ox) / scale)
  const y = Math.round((e.clientY - oy) / scale)
  return { x: Math.max(0, Math.min(w - 1, x)), y: Math.max(0, Math.min(h - 1, y)) }
}

function touch(action: number, e: PointerEvent) {
  if (!size.value.w) return
  const { x, y } = toDevice(e)
  send({ type: 'touch', action, x, y, width: size.value.w, height: size.value.h, pressure: action === 1 ? 0 : 1 })
}

function onPointerDown(e: PointerEvent) {
  if (e.button === 2) {
    send({ type: 'backOrScreenOn', action: 0 })
    send({ type: 'backOrScreenOn', action: 1 })
    return
  }
  if (e.button !== 0) return
  pressed = true
  canvas.value?.setPointerCapture(e.pointerId)
  touch(0, e)
}
function onPointerMove(e: PointerEvent) {
  if (pressed) touch(2, e)
}
function onPointerUp(e: PointerEvent) {
  if (!pressed) return
  pressed = false
  touch(1, e)
}
function onWheel(e: WheelEvent) {
  if (!size.value.w) return
  e.preventDefault()
  const { x, y } = toDevice(e)
  send({
    type: 'scroll',
    x,
    y,
    width: size.value.w,
    height: size.value.h,
    hscroll: e.deltaX ? -Math.sign(e.deltaX) : 0,
    vscroll: e.deltaY ? -Math.sign(e.deltaY) : 0,
  })
}

function onKeyDown(e: KeyboardEvent) {
  if (!session.value) return
  if (e.isComposing) return
  const code = DOM_KEY_MAP[e.key]
  if (code !== undefined) {
    e.preventDefault()
    send({ type: 'key', action: 0, keycode: code, repeat: e.repeat ? 1 : 0, metastate: 0 })
    return
  }
  if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
    e.preventDefault()
    send({ type: 'text', text: e.key })
  }
}
function onKeyUp(e: KeyboardEvent) {
  const code = DOM_KEY_MAP[e.key]
  if (code !== undefined) send({ type: 'key', action: 1, keycode: code, repeat: 0, metastate: 0 })
}
// 中文等输入法上屏的文本
function onCompositionEnd(e: CompositionEvent) {
  if (e.data) send({ type: 'text', text: e.data })
}

function toggleScreen() {
  screenOn.value = !screenOn.value
  send({ type: 'setDisplayPower', on: screenOn.value })
}

/** 侧边工具栏宽度（w-11），窗口内容宽度 = 视频宽度 + 工具栏 */
const TOOLBAR_W = 44

/**
 * 按视频流分辨率调整窗口：首帧与每次旋转（分辨率变化）时触发，横屏流得到横向窗口。
 * 按比例缩放到屏幕可用区域的 85% 以内，且不放大超过视频原始尺寸。
 */
function fitWindow(w: number, h: number) {
  // 全屏时窗口尺寸由系统决定，旋转只需 canvas 自适应；强行 setSize 会打乱全屏布局
  if (toolbar.fullscreen.value) return
  const maxW = window.screen.availWidth * 0.85 - TOOLBAR_W
  const maxH = window.screen.availHeight * 0.85
  const scale = Math.min(maxW / w, maxH / h, 1)
  const width = Math.round(w * scale) + TOOLBAR_W
  const height = Math.round(h * scale)
  getCurrentWindow()
    .setSize(new LogicalSize(width, height))
    .catch((e) => console.warn('调整窗口尺寸失败:', e))
}

async function stop() {
  if (stopped) return
  stopped = true
  // 断开前先松开按住的键：scrcpy-server 退出时不会替我们补发
  await holdKey.flush()
  if (session.value) await api.scrcpyStop(session.value.id).catch(() => {})
  player?.close()
}

onMounted(async () => {
  logTiming('页面挂载')
  const win = getCurrentWindow()
  win.onCloseRequested(async () => {
    await stop()
  })
  window.addEventListener('keydown', onKeyDown)
  window.addEventListener('keyup', onKeyUp)
  window.addEventListener('compositionend', onCompositionEnd)

  if (!ScrcpyPlayer.supported()) {
    status.value = 'error'
    error.value = '当前 WebView 不支持 WebCodecs，无法解码视频（需 macOS 13+ / WebView2 94+）'
    return
  }
  player = new ScrcpyPlayer(canvas.value!)
  player.onSize = (w, h) => {
    if (!size.value.w) logTiming(`首帧解码上屏 ${w}x${h}`)
    size.value = { w, h }
    status.value = 'playing'
    fitWindow(w, h)
  }
  player.onEnd = () => {
    if (!stopped) status.value = 'ended'
  }
  player.onError = (m) => console.warn('decoder:', m)

  const channel = new Channel<ArrayBuffer>()
  channel.onmessage = (msg) => player?.push(msg as ArrayBuffer)
  try {
    logTiming('调用 scrcpy_start')
    session.value = await api.scrcpyStart(serial.value, channel)
    logTiming('scrcpy_start 返回')
    await win.setTitle(`操控 - ${session.value.deviceName || serial.value}`)
  } catch (e) {
    status.value = 'error'
    error.value = errText(e)
  }
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown)
  window.removeEventListener('keyup', onKeyUp)
  window.removeEventListener('compositionend', onCompositionEnd)
  stop()
})

/** hold：支持长按的键码，按住与松开分别发送；其余按钮点击时执行 run */
type Tool = { label: string; title: string } & ({ run: () => void; hold?: undefined } | { hold: number; run?: undefined })
const tools: Tool[] = [
  { label: '◁', title: '返回', run: () => pressKey(KEY.BACK) },
  { label: '○', title: '主页', run: () => pressKey(KEY.HOME) },
  { label: '▢', title: '最近任务', run: () => pressKey(KEY.APP_SWITCH) },
  { label: '⏻', title: '电源键（可长按，效果由设备系统设置决定）', hold: KEY.POWER },
  // 历史实现：点击后立即发送按下与松开，设备始终识别为短按
  // { label: '⏻', title: '电源键', run: () => pressKey(KEY.POWER) },
  { label: '＋', title: '音量+', run: () => pressKey(KEY.VOLUME_UP) },
  { label: '－', title: '音量-', run: () => pressKey(KEY.VOLUME_DOWN) },
  { label: '☰', title: '通知栏', run: () => send({ type: 'expandNotificationPanel' }) },
  { label: '⟳', title: '旋转', run: () => send({ type: 'rotateDevice' }) },
]
</script>

<template>
  <div class="relative flex h-full overflow-hidden bg-black select-none">
    <div class="relative flex min-w-0 flex-1 items-center justify-center">
      <canvas
        ref="canvas"
        class="h-full w-full object-contain outline-none"
        :class="status === 'playing' ? '' : 'invisible'"
        tabindex="0"
        @pointerdown="onPointerDown"
        @pointermove="onPointerMove"
        @pointerup="onPointerUp"
        @pointercancel="onPointerUp"
        @wheel="onWheel"
        @contextmenu.prevent
      />
      <div
        v-if="status !== 'playing'"
        class="absolute inset-0 flex items-center justify-center p-8 text-center text-sm"
      >
        <span v-if="status === 'connecting'" class="text-zinc-400">正在启动 scrcpy…</span>
        <span v-else-if="status === 'ended'" class="text-zinc-400">投屏已结束（设备断开或 server 退出）</span>
        <span v-else class="text-rose-400">{{ error }}</span>
      </div>
    </div>
    <!-- 非全屏：常驻侧栏；全屏：浮在右侧，隐藏时滑出屏幕，视频占满整屏 -->
    <div
      class="flex w-11 shrink-0 flex-col items-center gap-1 border-l border-zinc-800 bg-zinc-950 py-2"
      :class="
        toolbar.fullscreen.value
          ? [
              'absolute inset-y-0 right-0 z-10 bg-zinc-950/90 shadow-2xl backdrop-blur transition-transform duration-200 ease-out',
              toolbar.visible.value ? 'translate-x-0' : 'pointer-events-none translate-x-full',
            ]
          : ''
      "
      @mouseenter="toolbar.onToolbarEnter"
      @mouseleave="toolbar.onToolbarLeave"
    >
      <button
        v-for="t in tools"
        :key="t.title"
        :title="t.title"
        class="flex h-9 w-9 items-center justify-center rounded text-base text-zinc-300 hover:bg-zinc-800 disabled:opacity-30"
        :class="{ '!bg-zinc-700 !text-zinc-50': t.hold !== undefined && holdKey.held.value === t.hold }"
        :disabled="status !== 'playing'"
        @pointerdown="t.hold !== undefined && holdKey.press(t.hold, $event)"
        @pointerup="t.hold !== undefined && holdKey.release()"
        @pointercancel="t.hold !== undefined && holdKey.release()"
        @lostpointercapture="t.hold !== undefined && holdKey.release()"
        @contextmenu.prevent
        @click="t.hold !== undefined ? holdKey.click(t.hold, $event) : t.run()"
      >
        {{ t.label }}
      </button>
      <button
        title="关闭/点亮手机屏幕（投屏继续）"
        class="mt-auto flex h-9 w-9 items-center justify-center rounded text-xs text-zinc-300 hover:bg-zinc-800 disabled:opacity-30"
        :disabled="status !== 'playing'"
        @click="toggleScreen"
      >
        {{ screenOn ? '熄屏' : '亮屏' }}
      </button>
    </div>
  </div>
</template>
