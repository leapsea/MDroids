<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import PageHeader from '../components/PageHeader.vue'
import PairDialog from '../components/PairDialog.vue'
import TableHead from '../components/TableHead.vue'
import { api, type Discovered } from '../api'
import { useToast } from '../stores/toast'
import { fmtTime } from '../lib/format'
import { useTable } from '../composables/useTable'

const toast = useToast()
const items = ref<Discovered[]>([])
const onlyUnconnected = ref(true)
/**
 * 配对弹窗：null 关闭；host 为空表示手动配对；connectAddr 有值表示连接失败后的回退配对，配对后自动重连
 */
const pairing = ref<{ host?: string; pairPort?: number; connectAddr?: string } | null>(null)
const busy = ref<string | null>(null)
let unlisten: UnlistenFn | null = null
let timer: number | undefined

const kindLabel = { connect: '可连接', pairing: '等待配对', legacy: 'adb tcpip' } as const
const shown = computed(() => items.value.filter((d) => !onlyUnconnected.value || !d.connected))
const table = useTable<Discovered>('discovery', shown, [
  { key: 'name', label: '实例名', width: 200, flex: true, sort: (d) => d.name },
  { key: 'kind', label: '类型', width: 160, sort: (d) => kindLabel[d.kind] },
  { key: 'addr', label: '地址', width: 192, sort: (d) => `${d.host}:${d.port}` },
  { key: 'source', label: '来源', width: 80, sort: (d) => d.source },
  { key: 'seen', label: '发现时间', width: 160, sort: (d) => d.lastSeen },
  { key: 'ops', label: '操作', width: 88, align: 'right', fixed: true },
], { defaultSort: { key: 'addr', dir: 'asc' } }) // 默认按地址升序，数字段按数值比较（.9 排在 .10 前）

async function load() {
  try {
    items.value = await api.listDiscovered()
  } catch (e) {
    toast.err(e)
  }
}

async function connect(d: Discovered) {
  busy.value = d.name + d.port
  const addr = `${d.host}:${d.port}`
  try {
    toast.ok(await api.connectDevice(addr))
    await load()
  } catch (e) {
    // 无线调试（TLS）服务连接失败多为未配对：回退到配对流程；adb tcpip 方式无需配对，直接报错
    if (d.kind === 'connect') pairing.value = { host: d.host, connectAddr: addr }
    else toast.err(e)
  } finally {
    busy.value = null
  }
}

onMounted(async () => {
  unlisten = await listen('discovery:changed', () => load())
  load()
  // adb server 自身的 mdns 结果没有事件，定时刷新
  timer = window.setInterval(load, 5000)
})
onUnmounted(() => {
  unlisten?.()
  clearInterval(timer)
})
</script>

<template>
  <PageHeader title="设备发现" sub="通过 mDNS 发现局域网内开启了无线调试的设备（Android 11+）">
    <label class="flex items-center gap-1.5 text-sm text-zinc-400">
      <input v-model="onlyUnconnected" type="checkbox" class="accent-emerald-500" />只看未连接
    </label>
    <button class="btn-ghost" @click="pairing = {}">手动配对</button>
    <button class="btn-ghost" @click="load">刷新</button>
  </PageHeader>

  <div class="flex min-h-0 flex-1 flex-col p-6">
    <div class="card min-h-0 overflow-auto">
      <table class="grid-table" :style="table.style">
        <TableHead :table="table" />
        <tbody>
          <tr v-for="d in table.sorted" :key="`${d.name}-${d.kind}-${d.port}`">
            <td class="truncate font-mono text-xs text-zinc-200" :title="d.name"><span>{{ d.name }}</span></td>
            <td>
              <span
                class="badge"
                :class="{
                  'bg-sky-900 text-sky-300': d.kind === 'connect',
                  'bg-amber-900 text-amber-300': d.kind === 'pairing',
                  'bg-zinc-800 text-zinc-400': d.kind === 'legacy',
                }"
                >{{ kindLabel[d.kind] }}</span
              >
              <span v-if="d.connected" class="badge ml-1 bg-emerald-900 text-emerald-300">已连接</span>
            </td>
            <!-- 选中高亮范围由 style.css 中 grid-table 的全局规则处理，文字须包在 span 内 -->
            <td class="font-mono text-xs"><span>{{ d.host }}:{{ d.port }}</span></td>
            <!-- 旧方案：单元格级 select-none / select-text，已提升为全局规则
            <td class="select-none font-mono text-xs"><span class="select-text">{{ d.host }}:{{ d.port }}</span></td>
            -->
            <!-- 旧方案：inline-block 无效，单元格仍会绘制行尾选区间隙
            <td class="font-mono text-xs"><span class="inline-block">{{ d.host }}:{{ d.port }}</span></td>
            -->
            <td class="text-xs text-zinc-500"><span>{{ d.source === 'mdns+adb' ? 'mdns / adb' : d.source }}</span></td>
            <td class="text-xs text-zinc-500"><span>{{ fmtTime(d.lastSeen) }}</span></td>
            <td class="text-right">
              <button v-if="d.kind === 'pairing'" class="btn-primary !py-1 text-xs" @click="pairing = { host: d.host, pairPort: d.port }">
                配对
              </button>
              <button
                v-else-if="!d.connected"
                class="btn-primary !py-1 text-xs"
                :disabled="busy === d.name + d.port"
                @click="connect(d)"
              >
                连接
              </button>
            </td>
          </tr>
          <tr v-if="!shown.length">
            <td colspan="6" class="py-10 text-center text-sm text-zinc-500">
              暂未发现新设备。请在手机「开发者选项 → 无线调试」中开启，并确保与电脑处于同一局域网。
            </td>
          </tr>
        </tbody>
      </table>
    </div>
    <p class="mt-3 text-xs text-zinc-500">
      首次连接：手机上点「使用配对码配对设备」，此处出现「等待配对」条目后点击配对并输入 6 位配对码；配对成功后 adb
      会自动连接。连接过的设备会自动连接，离线时不在此显示；自动连接失败（如只用 USB 连过、未配对无线调试）或需要重新授权的设备仍会列出。在「设备」页移除后不再自动连接。
    </p>
  </div>

  <PairDialog
    v-if="pairing"
    :host="pairing.host"
    :pair-port="pairing.pairPort"
    :connect-addr="pairing.connectAddr"
    @done="load"
    @close="pairing = null"
  />
</template>
