import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { api, errText, type DownloadCreated, type DownloadProgress, type UploadProgress } from '../api'

/** queued：已创建、等待同设备前序任务完成；其余状态与后端一致 */
export type DownloadStatus = 'queued' | DownloadProgress['status']

export interface DownloadTask {
  id: string
  /** 传输方向；上传任务的 localDir / dest 为设备上的目标目录 */
  kind: 'download' | 'upload'
  /** 上传源的本地绝对路径；下载任务为空串 */
  localPath: string
  serial: string
  remote: string
  /** 远端文件 / 目录名，用于列表标题 */
  name: string
  /** 用户选择的保存目录 */
  localDir: string
  status: DownloadStatus
  isDir: boolean
  bytes: number
  total: number | null
  files: number
  totalFiles: number
  current: string
  /** 最终保存路径；后端确定目标前等于 localDir */
  dest: string
  error: string | null
  /** 实时速度（字节/秒），按最近 SPEED_WINDOW_MS 内的采样计算 */
  speed: number
  /** 由后端创建并执行（拖出下载）：没有命令返回值，最终状态以进度事件为准，排队中取消也要通知后端 */
  external: boolean
  /** 已请求取消、等待后端确认 */
  cancelling: boolean
  /** 飞入动画是否已落到下载中心图标：落地后才计入角标，形成「飞过去 → 角标 +1」的反馈 */
  landed: boolean
  createdAt: number
  finishedAt: number | null
}

export interface DownloadSpec {
  serial: string
  remote: string
  localDir: string
}

export interface UploadSpec {
  serial: string
  localPath: string
  remoteDir: string
}

const SPEED_WINDOW_MS = 3000
/** 进度事件可能停顿（大文件握手、目录统计），定时补采样让速度自然衰减而不是停在旧值 */
const SPEED_TICK_MS = 1000

const TERMINAL: DownloadStatus[] = ['done', 'failed', 'cancelled']
export const isTerminal = (s: DownloadStatus) => TERMINAL.includes(s)

/**
 * 全局传输任务中心。上传任务由前端创建并执行，进度经命令的 Channel 返回；下载任务有两个来源：
 * - 按钮下载：前端创建（queued），执行时把 taskId 交给后端，最终状态以命令返回值为准（事件与返回值到达顺序不保证）；
 * - 拖出下载：松手后由后端创建并执行，经 download:created 加入列表，最终状态以进度事件为准。
 * 两者的进度都经 download:progress 推送。
 * 仅保存在内存中，应用重启后清空。
 */
export const useDownloads = defineStore('downloads', () => {
  const tasks = ref<DownloadTask[]>([])
  // 速度采样不需要响应式，放在 store 外的普通 Map 中
  const samples = new Map<string, { t: number; b: number }[]>()
  let started = false
  let seq = 0
  let ticker: ReturnType<typeof setInterval> | null = null

  const find = (id: string) => tasks.value.find((t) => t.id === id)

  async function init() {
    if (started) return
    started = true
    await listen<DownloadProgress>('download:progress', (e) => applyProgress(e.payload))
    await listen<DownloadCreated[]>('download:created', (e) => adopt(e.payload))
  }

  function applyProgress(p: DownloadProgress) {
    const t = find(p.taskId)
    // 已由命令返回值收尾的任务忽略迟到事件，避免状态回退
    if (!t || isTerminal(t.status)) return
    Object.assign(t, {
      status: p.status,
      isDir: p.isDir,
      bytes: p.bytes,
      total: p.total,
      files: p.files,
      totalFiles: p.totalFiles,
      current: p.current,
      dest: p.dest,
      error: p.error,
    })
    // 拖出下载没有命令返回值，收到最终状态即收尾
    if (t.external && isTerminal(p.status)) finish(t, p.status)
    else sample(t)
  }

  function sample(t: DownloadTask) {
    const now = performance.now()
    const list = samples.get(t.id) ?? []
    list.push({ t: now, b: t.bytes })
    while (list.length > 2 && now - list[0].t > SPEED_WINDOW_MS) list.shift()
    samples.set(t.id, list)
    const first = list[0]
    const dt = (now - first.t) / 1000
    t.speed = dt > 0.2 ? Math.max(0, (t.bytes - first.b) / dt) : t.speed
  }

  function ensureTicker() {
    if (ticker) return
    ticker = setInterval(() => {
      const running = tasks.value.filter((t) => t.status === 'running')
      running.forEach(sample)
      if (!tasks.value.some((t) => !isTerminal(t.status)) && ticker) {
        clearInterval(ticker)
        ticker = null
      }
    }, SPEED_TICK_MS)
  }

  /** 新任务的初始状态（queued） */
  function makeTask(id: string, s: DownloadSpec, external: boolean): DownloadTask {
    return {
      id,
      kind: 'download',
      localPath: '',
      serial: s.serial,
      remote: s.remote,
      name: s.remote.replace(/\/+$/, '').split('/').pop() || s.remote,
      localDir: s.localDir,
      status: 'queued',
      isDir: false,
      bytes: 0,
      total: null,
      files: 0,
      totalFiles: 0,
      current: '',
      dest: s.localDir,
      error: null,
      speed: 0,
      external,
      cancelling: false,
      // 拖出下载没有飞入动画，直接计入角标
      landed: external,
      createdAt: Date.now(),
      finishedAt: null,
    }
  }

  /** 新任务排在最前 */
  function prepend(created: DownloadTask[]) {
    tasks.value = [...[...created].reverse(), ...tasks.value]
    ensureTicker()
  }

  /** 批量创建任务（queued），返回与 specs 顺序一致的 taskId */
  function create(specs: DownloadSpec[]): string[] {
    const now = Date.now().toString(36)
    const created = specs.map((s) => makeTask(`dl-${now}-${(++seq).toString(36)}`, s, false))
    prepend(created)
    return created.map((t) => t.id)
  }

  /** 批量创建上传任务（queued），返回与 specs 顺序一致的 taskId */
  function createUpload(specs: UploadSpec[]): string[] {
    const now = Date.now().toString(36)
    const created = specs.map((s): DownloadTask => {
      // 本地路径可能是 Windows 反斜杠分隔
      const name = s.localPath.split(/[\\/]/).filter(Boolean).pop() ?? s.localPath
      const remote = `${s.remoteDir.replace(/\/+$/, '')}/${name}`
      const base = makeTask(`ul-${now}-${(++seq).toString(36)}`, { serial: s.serial, remote, localDir: s.remoteDir }, false)
      return { ...base, kind: 'upload', localPath: s.localPath }
    })
    prepend(created)
    return created.map((t) => t.id)
  }

  /** 接管后端创建的拖出下载任务 */
  function adopt(list: DownloadCreated[]) {
    prepend(list.map((c) => makeTask(c.taskId, c, true)))
  }

  /** 飞入动画结束：任务计入角标 */
  function land(ids: string[]) {
    for (const id of ids) {
      const t = find(id)
      if (t) t.landed = true
    }
  }

  function finish(t: DownloadTask, status: DownloadStatus, patch: Partial<DownloadTask> = {}) {
    Object.assign(t, { status, speed: 0, cancelling: false, current: '', finishedAt: Date.now() }, patch)
    samples.delete(t.id)
  }

  /** 执行上传并把进度写回任务 */
  function push(t: DownloadTask, onUpload?: (p: UploadProgress) => void) {
    return api.pushFile(t.serial, t.localPath, t.localDir, t.id, (p) => {
      // 迟到的进度消息不能改写已收尾的任务
      if (isTerminal(t.status)) return
      Object.assign(t, { status: 'running', ...p })
      sample(t)
      onUpload?.(p)
    })
  }

  /** 执行任务；失败 / 取消时抛出错误，供调用方汇总 */
  async function run(id: string, onUpload?: (p: UploadProgress) => void): Promise<string> {
    const t = find(id)
    if (!t) throw new Error('传输任务不存在')
    if (t.status === 'cancelled') throw new Error('已取消')
    t.status = 'planning'
    sample(t)
    try {
      const upload = t.kind === 'upload'
      const path = upload ? await push(t, onUpload) : await api.pullPath(t.serial, t.remote, t.localDir, id)
      finish(t, 'done', {
        // 上传任务保持显示目标目录
        dest: upload ? t.dest : path,
        bytes: Math.max(t.bytes, t.total ?? 0),
        files: Math.max(t.files, t.totalFiles),
        error: null,
      })
      return path
    } catch (e) {
      const msg = errText(e)
      t.cancelling || msg === '已取消' ? finish(t, 'cancelled') : finish(t, 'failed', { error: msg })
      throw e
    }
  }

  async function cancel(id: string) {
    const t = find(id)
    if (!t || isTerminal(t.status)) return
    // 按钮下载中尚未开始的任务直接在前端取消，run 时跳过；拖出下载由后端排队，必须通知后端
    if (t.status === 'queued' && !t.external) return finish(t, 'cancelled')
    t.cancelling = true
    await api.cancelDownload(id)
  }

  function remove(id: string) {
    const t = find(id)
    if (t && !isTerminal(t.status)) return
    tasks.value = tasks.value.filter((x) => x.id !== id)
  }

  function clearFinished() {
    tasks.value = tasks.value.filter((t) => !isTerminal(t.status))
  }

  async function reveal(id: string) {
    await api.revealDownload(id)
  }

  const active = computed(() => tasks.value.filter((t) => !isTerminal(t.status)))
  /** 角标数字：进行中且已落地的任务 */
  const badge = computed(() => active.value.filter((t) => t.landed).length)
  /** 进行中任务的整体进度（0~1）；没有可计算总量的任务时为 null */
  const overall = computed(() => {
    const known = active.value.filter((t) => t.total && t.bytes <= t.total)
    const total = known.reduce((a, t) => a + (t.total ?? 0), 0)
    return total ? known.reduce((a, t) => a + t.bytes, 0) / total : null
  })
  const speed = computed(() => active.value.reduce((a, t) => a + t.speed, 0))

  return { tasks, active, badge, overall, speed, init, create, createUpload, land, run, cancel, remove, clearFinished, reveal }
})
