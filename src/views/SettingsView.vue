<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import PageHeader from '../components/PageHeader.vue'
import { api, type Settings } from '../api'
import { useToast } from '../stores/toast'

const toast = useToast()
const s = ref<Settings | null>(null)
const saving = ref(false)

// UI 以 Mbps 展示码率
const bitRateMbps = computed({
  get: () => (s.value ? s.value.scrcpy.videoBitRate / 1_000_000 : 8),
  set: (v: number) => {
    if (s.value) s.value.scrcpy.videoBitRate = Math.round(v * 1_000_000)
  },
})

const sizePresets = [
  { label: '不限制（原始分辨率）', value: 0 },
  { label: '1920', value: 1920 },
  { label: '1280', value: 1280 },
  { label: '1024', value: 1024 },
  { label: '800', value: 800 },
]

async function pickBackupDir() {
  const d = await open({ directory: true, title: '选择备份根目录' })
  if (typeof d === 'string' && s.value) s.value.backup.dir = d
}

async function save() {
  saving.value = true
  try {
    s.value = await api.saveSettings(s.value!)
    toast.ok('设置已保存')
  } catch (e) {
    toast.err(e)
  } finally {
    saving.value = false
  }
}

onMounted(async () => {
  s.value = await api.getSettings()
})
</script>

<template>
  <PageHeader title="设置" sub="platform-tools 来源请在仪表盘中切换">
    <button class="btn-primary" :disabled="saving || !s" @click="save">保存</button>
  </PageHeader>

  <div v-if="s" class="max-w-3xl space-y-6 p-6">
    <section class="card p-5">
      <h2 class="mb-4 text-sm font-semibold text-zinc-100">scrcpy 投屏</h2>
      <div class="grid grid-cols-3 gap-4">
        <div>
          <span class="label">最大分辨率（长边像素）</span>
          <select v-model.number="s.scrcpy.maxSize" class="input">
            <option v-for="p in sizePresets" :key="p.value" :value="p.value">{{ p.label }}</option>
          </select>
        </div>
        <div>
          <span class="label">码率（Mbps）</span>
          <input v-model.number="bitRateMbps" type="number" min="1" max="64" step="1" class="input" />
        </div>
        <div>
          <span class="label">最大帧率</span>
          <input v-model.number="s.scrcpy.maxFps" type="number" min="5" max="120" class="input" />
        </div>
      </div>
      <div class="mt-4 grid grid-cols-2 gap-2 text-sm">
        <label class="flex items-center gap-2"
          ><input v-model="s.scrcpy.stayAwake" type="checkbox" class="accent-emerald-500" />投屏时保持唤醒</label
        >
        <label class="flex items-center gap-2"
          ><input v-model="s.scrcpy.showTouches" type="checkbox" class="accent-emerald-500" />显示触摸点</label
        >
        <label class="flex items-center gap-2"
          ><input
            v-model="s.scrcpy.turnScreenOff"
            type="checkbox"
            class="accent-emerald-500"
          />投屏时关闭手机屏幕</label
        >
        <label class="flex items-center gap-2"
          ><input v-model="s.scrcpy.powerOffOnClose" type="checkbox" class="accent-emerald-500" />关闭投屏时锁屏</label
        >
      </div>
      <p class="mt-3 text-xs text-zinc-500">修改后对新打开的操控窗口生效。</p>
    </section>

    <section class="card p-5">
      <h2 class="mb-4 text-sm font-semibold text-zinc-100">设备截图</h2>
      <label class="mb-4 flex items-center gap-2 text-sm">
        <input v-model="s.screenshot.enabled" type="checkbox" class="accent-emerald-500" />自动刷新设备列表截图
      </label>
      <div class="grid grid-cols-3 gap-4">
        <div>
          <span class="label">刷新间隔（秒）</span>
          <input v-model.number="s.screenshot.intervalSecs" type="number" min="2" class="input" />
        </div>
        <div>
          <span class="label">并发截图数</span>
          <input v-model.number="s.screenshot.concurrency" type="number" min="1" max="32" class="input" />
        </div>
        <div>
          <span class="label">缩略图宽度（像素）</span>
          <input v-model.number="s.screenshot.thumbWidth" type="number" min="120" max="720" class="input" />
        </div>
      </div>
      <p class="mt-3 text-xs text-zinc-500">设备较多时适当增大间隔、降低并发，避免占满 USB 带宽与 CPU。</p>
    </section>

    <section class="card p-5">
      <h2 class="mb-4 text-sm font-semibold text-zinc-100">备份</h2>
      <div>
        <span class="label">备份根目录（为空时使用「下载/MDroids-Backup」）</span>
        <div class="flex gap-2">
          <input
            :value="s.backup.dir ?? ''"
            readonly
            class="input cursor-pointer font-mono"
            placeholder="默认"
            @click="pickBackupDir"
          />
          <button class="btn-ghost" @click="pickBackupDir">选择</button>
          <button class="btn-ghost" :disabled="!s.backup.dir" @click="s.backup.dir = null">恢复默认</button>
        </div>
      </div>
      <div class="mt-4 grid grid-cols-2 gap-4">
        <div>
          <span class="label">同时备份设备数</span>
          <input v-model.number="s.backup.concurrency" type="number" min="1" max="32" class="input" />
        </div>
        <div>
          <span class="label">WiFi agent 端口</span>
          <input v-model.number="s.backup.agentPort" type="number" min="1024" max="65535" class="input" />
        </div>
      </div>
    </section>
  </div>
</template>
