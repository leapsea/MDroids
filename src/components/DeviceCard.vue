<script setup lang="ts">
/**
 * @description 设备卡片：截图为底图，底部为设备信息。
 * 操作入口分层（与顶部批量栏区分：批量栏作用于所选设备，卡片只作用于本台）：
 * - 点击截图区域：进入操控（仅在线）；
 * - 悬停时截图区顶部平铺图标行：文件 / 应用 / 截图 / 定时 / 备注 / 转无线 ｜ 重启 / 关机 / 移除（红色）；
 *   宽度不足时自动换行；离线时只显示离线可用的定时 / 备注 / 移除。
 * （上一版「右上角三图标 + ⋯ 菜单」的折叠方式已按需求改为平铺，旧实现以注释保留。）
 */
import { computed } from 'vue'
// import { computed, onUnmounted, ref } from 'vue'
import type { DeviceGroup, DeviceView } from '../api'
import { groupColor } from '../stores/groups'
import { thumbUrl } from '../lib/thumb'
import { deviceAddress, deviceName, fmtTime } from '../lib/format'

const props = defineProps<{ device: DeviceView; thumbTs?: number; selected: boolean; groups?: DeviceGroup[] }>()
const emit = defineEmits<{
  toggle: []
  remove: []
  shutdown: []
  reboot: []
  schedule: []
  control: []
  files: []
  apps: []
  note: []
  snapshot: []
  wireless: []
}>()

const online = computed(() => props.device.state === 'device' && !!props.device.serial)

/** 卡片操作事件名 */
type CardEvent = 'files' | 'apps' | 'snapshot' | 'schedule' | 'note' | 'wireless' | 'reboot' | 'shutdown' | 'remove'

/** 图标（16×16 viewBox 的 SVG 内容，静态常量） */
const ICONS: Record<CardEvent, string> = {
  files: '<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.5 1.5h4.5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z"/>',
  apps: '<rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1"/><rect x="9" y="9" width="4.5" height="4.5" rx="1"/>',
  snapshot:
    '<path d="M2.5 5.5A1.5 1.5 0 0 1 4 4h1.5l1-1.5h3l1 1.5H12a1.5 1.5 0 0 1 1.5 1.5v6A1.5 1.5 0 0 1 12 13H4a1.5 1.5 0 0 1-1.5-1.5z"/><circle cx="8" cy="8.5" r="2.2"/>',
  schedule: '<circle cx="8" cy="8" r="5.5"/><path d="M8 5v3l2 1.5"/>',
  note: '<path d="M10.5 3 13 5.5 6 12.5H3.5V10z"/>',
  wireless: '<path d="M2.5 6.5a8 8 0 0 1 11 0M4.5 8.8a5 5 0 0 1 7 0M6.6 11a2 2 0 0 1 2.8 0"/><circle cx="8" cy="13" r=".7" fill="currentColor"/>',
  reboot: '<path d="M13 8a5 5 0 1 1-1.5-3.5M13 3v2.5h-2.5"/>',
  shutdown: '<path d="M8 2.5V8M5 4.5a5 5 0 1 0 6 0"/>',
  remove: '<path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5"/>',
}

/**
 * 平铺的操作列表：按「查看 → 管理 → 危险」排序，危险组前加分隔。
 * 离线设备只保留按 uid 保存、离线也可用的操作（定时、备注、移除）。
 */
const actions = computed(() => {
  const on = online.value
  const noUid = !props.device.uid
  const list: { ev: CardEvent; label: string; show: boolean; disabled?: boolean; danger?: boolean; sep?: boolean }[] = [
    { ev: 'files', label: '文件管理', show: on },
    { ev: 'apps', label: '应用管理', show: on },
    { ev: 'snapshot', label: '保存截图', show: on },
    { ev: 'schedule', label: noUid ? '定时任务（读取设备信息中…）' : '定时任务', show: true, disabled: noUid },
    { ev: 'note', label: noUid ? '名称与备注（读取设备信息中…）' : '名称与备注', show: true, disabled: noUid },
    { ev: 'wireless', label: '转无线连接', show: on && props.device.transport === 'usb' },
    { ev: 'reboot', label: '重启', show: on, danger: true, sep: true },
    { ev: 'shutdown', label: '关机', show: on, danger: true },
    { ev: 'remove', label: '移除记录', show: true, danger: true, sep: !on },
  ]
  return list.filter((a) => a.show)
})

/** 触发卡片事件：逐个分支调用以保留 defineEmits 的类型检查 */
function fire(ev: CardEvent) {
  switch (ev) {
    case 'files':
      return emit('files')
    case 'apps':
      return emit('apps')
    case 'snapshot':
      return emit('snapshot')
    case 'schedule':
      return emit('schedule')
    case 'note':
      return emit('note')
    case 'wireless':
      return emit('wireless')
    case 'reboot':
      return emit('reboot')
    case 'shutdown':
      return emit('shutdown')
    case 'remove':
      return emit('remove')
  }
}

/* 「⋯」折叠菜单逻辑（已由上方平铺图标行取代）：
/~~ 「⋯」菜单宽度（px），用于右对齐定位 ~~/
const MENU_WIDTH = 168
/~~ 菜单定位（视口坐标）；null 为关闭 ~~/
const menuPos = ref<{ top: number; left: number } | null>(null)

/~~ 打开菜单：与按钮右对齐；靠近视口底部时向上展开 ~~/
function toggleMenu(e: MouseEvent) {
  if (menuPos.value) return closeMenu()
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
  const estHeight = online.value ? 260 : 130
  const top = r.bottom + 4 + estHeight > window.innerHeight ? Math.max(8, r.top - 4 - estHeight) : r.bottom + 4
  menuPos.value = { top, left: Math.max(8, r.right - MENU_WIDTH) }
  // 滚动或窗口尺寸变化时菜单会与按钮错位，直接关闭
  window.addEventListener('scroll', closeMenu, true)
  window.addEventListener('resize', closeMenu)
  window.addEventListener('keydown', onKey)
}
function closeMenu() {
  menuPos.value = null
  window.removeEventListener('scroll', closeMenu, true)
  window.removeEventListener('resize', closeMenu)
  window.removeEventListener('keydown', onKey)
}
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') closeMenu()
}
/~~ 菜单项：先关菜单再触发事件 ~~/
function pick(ev: 'schedule' | 'note' | 'wireless' | 'reboot' | 'shutdown' | 'remove') {
  closeMenu()
  // 逐个分支调用以保留 defineEmits 的类型检查
  if (ev === 'schedule') emit('schedule')
  else if (ev === 'note') emit('note')
  else if (ev === 'wireless') emit('wireless')
  else if (ev === 'reboot') emit('reboot')
  else if (ev === 'shutdown') emit('shutdown')
  else emit('remove')
}
onUnmounted(closeMenu)
*/
const stateLabel = computed(
  () =>
    ({
      device: '在线',
      unauthorized: '待授权',
      offline: '离线',
      disconnected: '未连接',
      authorizing: '授权中',
    })[props.device.state] ?? props.device.state,
)
// 状态点颜色走 currentColor，供 .status-dot 的实心点与渐变光晕共用
const stateClass = computed(() => {
  switch (props.device.state) {
    case 'device':
      return 'text-emerald-500'
    case 'unauthorized':
      return 'text-amber-500'
    default:
      return 'text-zinc-600'
  }
})
</script>

<template>
  <div
    class="group card relative overflow-hidden transition-colors"
    :class="selected ? 'border-emerald-600 ring-1 ring-emerald-600' : 'hover:border-zinc-700'"
  >
    <!-- 截图作为整卡底图：铺满卡片，信息区以半透明蒙层叠在底部 -->
    <div class="relative flex aspect-[9/16] flex-col bg-zinc-950">
      <img
        v-if="online && device.serial && thumbTs"
        :src="thumbUrl(device.serial, thumbTs)"
        class="absolute inset-0 h-full w-full object-cover object-top"
        draggable="false"
      />

      <label
        class="absolute top-2 left-2 z-20 flex h-5 w-5 cursor-pointer items-center justify-center rounded border border-zinc-600 bg-zinc-900/80"
        @click.stop
      >
        <input type="checkbox" class="accent-emerald-500" :checked="selected" @change="emit('toggle')" />
      </label>

      <!-- 上部：无截图时的占位提示 + 悬停管理层（不覆盖底部信息区，备注按钮始终可点） -->
      <div class="relative min-h-0 flex-1">
        <div
          v-if="!(online && device.serial && thumbTs)"
          class="flex h-full items-center justify-center px-4 text-center text-xs text-zinc-600"
        >
          <template v-if="device.state === 'unauthorized'">请在手机上允许 USB 调试</template>
          <template v-else-if="online">等待截图…</template>
          <template v-else>最后在线 {{ fmtTime(device.lastSeen) }}</template>
        </div>

        <!-- 在线：整块截图区可点击进入操控；悬停时底部浮出提示，不遮挡截图主体 -->
        <button
          v-if="online"
          class="absolute inset-0 z-0 flex cursor-pointer items-end justify-center pb-3 focus-visible:ring-2 focus-visible:ring-emerald-500 focus-visible:outline-none focus-visible:ring-inset"
          :title="`操控 ${deviceName(device)}`"
          @click="emit('control')"
        >
          <span
            class="rounded-full bg-zinc-950/70 px-2.5 py-0.5 text-xs text-zinc-100 opacity-0 transition-opacity group-hover:opacity-100"
            >点击操控</span
          >
        </button>

        <!--
          平铺图标行：位于截图区顶部、勾选框右侧，靠右排列，放不下时自动换行；仅悬停 / 键盘聚焦时显示。
          危险操作（重启 / 关机 / 移除）为红色，并以竖线分隔。
        -->
        <div
          class="pointer-events-none absolute top-2 right-2 left-9 z-20 flex justify-end opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100"
        >
          <div class="pointer-events-auto flex max-w-full flex-wrap items-center justify-end gap-0.5 rounded-md bg-zinc-950/70 p-0.5 backdrop-blur-sm">
            <template v-for="a in actions" :key="a.ev">
              <span v-if="a.sep" class="mx-0.5 h-4 w-px bg-zinc-600" aria-hidden="true" />
              <button
                class="card-icon"
                :class="{ '!text-rose-400 hover:!bg-rose-950': a.danger }"
                :disabled="a.disabled"
                :title="a.label"
                :aria-label="a.label"
                @click="fire(a.ev)"
              >
                <svg
                  viewBox="0 0 16 16"
                  width="14"
                  height="14"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.4"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  v-html="ICONS[a.ev]"
                />
              </button>
            </template>
          </div>
        </div>
        <!-- 右上角三图标 + ⋯ 折叠菜单（已由上方平铺图标行取代）：
        <!~~ 右上角图标栏：只占一角，左上角留给勾选框；菜单打开时保持可见 ~~>
        <div
          class="absolute top-2 right-2 z-20 flex items-center gap-0.5 rounded-md bg-zinc-950/70 p-0.5 opacity-0 backdrop-blur-sm transition-opacity group-focus-within:opacity-100 group-hover:opacity-100"
          :class="{ '!opacity-100': menuPos }"
        >
          <template v-if="online">
            <button class="card-icon" title="文件管理" aria-label="文件管理" @click="emit('files')">
              <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4">
                <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.5 1.5h4.5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z" />
              </svg>
            </button>
            <button class="card-icon" title="应用管理" aria-label="应用管理" @click="emit('apps')">
              <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4">
                <rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" /><rect x="9" y="2.5" width="4.5" height="4.5" rx="1" />
                <rect x="2.5" y="9" width="4.5" height="4.5" rx="1" /><rect x="9" y="9" width="4.5" height="4.5" rx="1" />
              </svg>
            </button>
            <button class="card-icon" title="保存截图" aria-label="保存截图" @click="emit('snapshot')">
              <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.4">
                <path d="M2.5 5.5A1.5 1.5 0 0 1 4 4h1.5l1-1.5h3l1 1.5H12a1.5 1.5 0 0 1 1.5 1.5v6A1.5 1.5 0 0 1 12 13H4a1.5 1.5 0 0 1-1.5-1.5z" />
                <circle cx="8" cy="8.5" r="2.2" />
              </svg>
            </button>
          </template>
          <button
            class="card-icon"
            :class="{ '!bg-zinc-700 !text-zinc-50': menuPos }"
            title="更多操作"
            aria-label="更多操作"
            aria-haspopup="menu"
            :aria-expanded="!!menuPos"
            @click="toggleMenu"
          >
            <svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor">
              <circle cx="3.5" cy="8" r="1.3" /><circle cx="8" cy="8" r="1.3" /><circle cx="12.5" cy="8" r="1.3" />
            </svg>
          </button>
        </div>

        <!~~ 「⋯」菜单：离线时只列离线可用项（按 uid 保存的定时任务、备注，以及移除记录） ~~>
        <Teleport to="body">
          <template v-if="menuPos">
            <div class="fixed inset-0 z-40" @click="closeMenu" @contextmenu.prevent="closeMenu" />
            <div
              role="menu"
              class="fixed z-50 rounded-lg border border-zinc-700 bg-zinc-900 py-1 text-sm shadow-2xl"
              :style="{ top: `${menuPos.top}px`, left: `${menuPos.left}px`, width: `${MENU_WIDTH}px` }"
            >
              <button role="menuitem" class="menu-item" :disabled="!device.uid" @click="pick('schedule')">定时任务…</button>
              <button
                role="menuitem"
                class="menu-item"
                :disabled="!device.uid"
                :title="device.uid ? '' : '读取设备信息中…'"
                @click="pick('note')"
              >
                名称与备注…
              </button>
              <button v-if="online && device.transport === 'usb'" role="menuitem" class="menu-item" @click="pick('wireless')">
                转无线连接
              </button>
              <template v-if="online">
                <div class="my-1 border-t border-zinc-800" />
                <button role="menuitem" class="menu-item text-rose-300" @click="pick('reboot')">重启</button>
                <button role="menuitem" class="menu-item text-rose-400" @click="pick('shutdown')">关机</button>
              </template>
              <div class="my-1 border-t border-zinc-800" />
              <button role="menuitem" class="menu-item text-rose-400" @click="pick('remove')">移除记录</button>
            </div>
          </template>
        </Teleport>
        -->
        <!-- 悬停整块管理层（已由上方「点击操控 + 右上角图标栏 + ⋯ 菜单」取代：按钮多且密、遮挡卡片信息、与批量栏重复）：
        <!~~ 按钮贴底排列、左右留 12px：顶部空出给勾选框，避免与之重叠 ~~>
        <div
          class="absolute inset-0 z-10 flex flex-col items-center justify-end gap-1.5 bg-zinc-950/45 px-3 pb-3 opacity-0 backdrop-blur-[1px] transition-opacity group-hover:opacity-100"
        >
          <div class="grid w-full grid-cols-2 gap-1.5">
            <button class="btn-primary col-span-2 justify-center !py-1" :disabled="!online" @click="emit('control')">操控</button>
            <button class="btn-ghost col-span-2 justify-center !py-1" :disabled="!online" @click="emit('files')">文件管理</button>
            <button class="btn-risk justify-center !px-0 !py-1" :disabled="!online" @click="emit('reboot')">重启</button>
            <button class="btn-danger justify-center !px-0 !py-1" :disabled="!online" @click="emit('shutdown')">关机</button>
            <!~~ 定时任务与编辑按 uid 保存，离线的已知设备也可用 ~~>
            <button class="btn-ghost justify-center !px-0 !py-1" :disabled="!device.uid" @click="emit('schedule')">定时</button>
            <button
              class="btn-ghost justify-center !px-0 !py-1"
              :disabled="!device.uid"
              :title="device.uid ? '编辑名称与备注' : '读取设备信息中…'"
              @click="emit('note')"
            >
              编辑
            </button>
            <!~~ 辅助操作与上方按钮同一风格；USB 设备多一个「转无线」，三个按钮平分一行 ~~>
            <div class="col-span-2 flex gap-1.5">
              <button class="btn-ghost flex-1 justify-center !px-0 !py-1" :disabled="!online" @click="emit('apps')">应用</button>
              <button class="btn-ghost flex-1 justify-center !px-0 !py-1" :disabled="!online" @click="emit('snapshot')">
                截图
              </button>
              <button
                v-if="device.transport === 'usb'"
                class="btn-ghost flex-1 justify-center !px-0 !py-1"
                :disabled="!online"
                @click="emit('wireless')"
              >
                转无线
              </button>
            </div>
            <button class="btn-danger col-span-2 justify-center !py-1" @click="emit('remove')">删除</button>
          </div>
        </div>
        -->
      </div>

      <!-- 下部：半透明磨砂蒙层上的设备信息 -->
      <div class="relative z-10 space-y-1 border-t border-zinc-800/40 bg-zinc-950/45 px-3 py-2 backdrop-blur-sm">
        <div class="flex items-center gap-1.5">
          <span class="status-dot shrink-0" :class="stateClass" :title="stateLabel" :aria-label="stateLabel" />
          <span class="truncate text-sm font-medium text-zinc-100" :title="deviceName(device)">{{
            deviceName(device)
          }}</span>
        </div>
        <div class="flex items-center gap-1.5 text-[11px] text-zinc-400">
          <span class="badge bg-zinc-800/80 text-zinc-300 uppercase">{{ device.transport }}</span>
          <span class="truncate font-mono" :title="deviceAddress(device)">{{ deviceAddress(device) }}</span>
        </div>
        <div v-if="device.note" class="truncate text-xs text-zinc-300" :title="device.note">{{ device.note }}</div>
        <!-- 分组标签：最多显示 2 个，其余以 +n 表示，悬停查看全部 -->
        <div v-if="groups?.length" class="flex items-center gap-1 overflow-hidden" :title="groups.map((g) => g.name).join('、')">
          <span v-for="g in groups.slice(0, 2)" :key="g.id" class="badge max-w-20 truncate" :class="groupColor(g.color).badge">{{
            g.name
          }}</span>
          <span v-if="groups.length > 2" class="text-[11px] text-zinc-400">+{{ groups.length - 2 }}</span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
/* 状态点：中心实心，外圈光晕由外向内从透明过渡到不透明 */
.status-dot {
  width: 12px;
  height: 12px;
  border-radius: 9999px;
  background: radial-gradient(
    circle closest-side,
    currentColor 0 42%,
    color-mix(in oklch, currentColor 45%, transparent) 55%,
    transparent 100%
  );
}
</style>
