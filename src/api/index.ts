// 后端命令的类型化封装：字段与 Rust 侧 serde(rename_all = "camelCase") 一一对应。
import { Channel, invoke } from '@tauri-apps/api/core'

export type AdbSource = 'managed' | 'system'

export interface ToolInfo {
  dir: string
  adbPath: string
  exists: boolean
  version: string | null
}

export interface AdbStatus {
  running: boolean
  version: number | null
  error: string | null
}

export interface Dashboard {
  platform: string
  source: AdbSource
  adb: AdbStatus
  activeAdbPath: string | null
  activeError: string | null
  managed: ToolInfo
  system: ToolInfo | null
  downloadUrl: string | null
  scrcpyVersion: string
  /** 内置版本（投屏协议按此版本适配） */
  scrcpyBuiltinVersion: string
  scrcpyDownloaded: boolean
  agentAvailable: boolean
}

export interface Settings {
  adbSource: AdbSource
  screenshot: { enabled: boolean; intervalSecs: number; concurrency: number; thumbWidth: number }
  scrcpy: {
    maxSize: number
    videoBitRate: number
    maxFps: number
    stayAwake: boolean
    showTouches: boolean
    turnScreenOff: boolean
    powerOffOnClose: boolean
  }
  backup: { dir: string | null; concurrency: number; agentPort: number }
}

export interface DeviceView {
  key: string
  serial: string | null
  /** 展示用地址：mDNS 自动连接的设备显示解析出的 ip:port，其余同 serial；操作设备仍用 serial */
  address: string | null
  uid: string | null
  state: string
  transport: 'usb' | 'tcp' | 'emulator'
  model: string
  brand: string
  androidVersion: string
  sdk: string
  alias: string
  note: string
  lastSeen: number | null
}

/** 导出 APK 的进度（字节） */
export interface ExportProgress {
  bytes: number
  total: number | null
}

export interface AppInfo {
  package: string
  apkPath: string
  system: boolean
  /** 已冻结（pm disable-user） */
  disabled: boolean
}

export interface RemoteEntry {
  name: string
  mode: number
  size: number
  mtime: number
  isDir: boolean
  isLink: boolean
}

/** 单个上传项（文件或文件夹）的进度 */
export interface UploadProgress {
  bytes: number
  /** 全部为空文件时为 null */
  total: number | null
  isDir: boolean
  files: number
  totalFiles: number
  current: string
}

/** 下载任务进度（后端 download:progress 事件） */
export interface DownloadProgress {
  taskId: string
  serial: string
  remote: string
  status: 'planning' | 'running' | 'done' | 'failed' | 'cancelled'
  isDir: boolean
  bytes: number
  /** 总字节数；统计中为 null。sync v1 的 size 为 u32，超 4GB 会回绕，bytes > total 时应视为未知 */
  total: number | null
  files: number
  totalFiles: number
  current: string
  dest: string
  error: string | null
}

/** 「按键」行为支持的按键，对应 Android KEYCODE_* */
export type KeyName = 'back' | 'home' | 'power' | 'volumeUp' | 'volumeDown' | 'menu' | 'appSwitch' | 'enter' | 'wakeup'

/**
 * 任务行为（快捷指令中的一个动作），与 Rust `TaskAction` 一一对应。
 * 批量操作直接执行单个行为；编排任务由多个行为组成有序步骤。
 */
/** 拖出到访达的一项；folder 为多台设备时的设备子文件夹名，为空时 remotes 只有一项 */
export interface DragEntry {
  serial: string
  remotes: string[]
  isDir: boolean
  folder: string | null
}

/** 拖出下载新建的任务（后端 download:created 事件） */
export interface DownloadCreated {
  taskId: string
  serial: string
  remote: string
  localDir: string
}

export type TaskAction =
  /** activity 为空时由后端自动识别桌面 / 电视桌面入口 */
  | { type: 'launchApp'; package: string; activity?: string }
  | { type: 'stopApp'; package: string }
  | { type: 'shell'; command: string }
  | { type: 'installApk'; path: string }
  | { type: 'reboot' }
  | { type: 'shutdown' }
  /** 随机延迟：在 [minSecs, maxSecs] 内均匀取值，可为小数；两者相等即固定延迟 */
  | { type: 'delay'; minSecs: number; maxSecs: number }
  // 固定延迟（已由区间随机取代）：| { type: 'delay'; secs: number }
  /** 坐标为设备当前方向下的物理像素 */
  | { type: 'tap'; x: number; y: number }
  | { type: 'swipe'; x1: number; y1: number; x2: number; y2: number; durationMs: number }
  | { type: 'key'; key: KeyName }
  /** 仅支持可打印 ASCII（adb input text 的限制） */
  | { type: 'inputText'; text: string }
  /** 等待开机完成：requireLauncher 额外要求桌面已在前台 */
  | { type: 'waitBoot'; timeoutSecs: number; requireLauncher: boolean }
  | { type: 'screenshot' }

/** 编排任务中的一个步骤 */
export interface TaskStep {
  /** 前端生成的稳定 id，用作列表 key */
  id: string
  action: TaskAction
  /** 本步失败后仍继续执行后续步骤 */
  continueOnError: boolean
}

export interface Task {
  id: number
  name: string
  cron: string
  /** 有序步骤：同一台设备上按顺序串行执行 */
  steps: TaskStep[]
  // 单行为模型字段（已由 steps 取代）：
  // action: TaskAction
  targets: { all: boolean; uids: string[]; groupIds: number[] }
  enabled: boolean
  lastRunAt: number | null
  nextRunAt: number | null
}

/** 单个步骤的执行结果 */
export interface StepResult {
  index: number
  actionType: TaskAction['type']
  /** 执行时的行为描述快照 */
  summary: string
  ok: boolean
  /** 因前序步骤失败而未执行 */
  skipped: boolean
  output: string
  durationMs: number
}

/** 单台设备上一次流程的结果 */
export interface DeviceRunResult {
  serial: string
  uid: string | null
  label: string
  ok: boolean
  /** 第一个失败步骤的序号（0 起） */
  failedStep: number | null
  durationMs: number
  steps: StepResult[]
}

export interface TaskRun {
  id: number
  taskId: number
  taskName: string
  startedAt: number
  finishedAt: number
  /** 全部步骤成功的设备数 */
  success: number
  /** 存在失败步骤的设备数 */
  failed: number
  /** 文本摘要（无结构化结果时回退展示） */
  detail: string
  devices: DeviceRunResult[]
}

/** 执行进度事件 tasks:progress */
export interface StepProgress {
  taskId: number
  serial: string
  index: number
  total: number
  ok: boolean
}

export interface BatchResult {
  serial: string
  ok: boolean
  output: string
}

/** 设备分组（标签语义，一台设备可属于多个分组） */
export interface DeviceGroup {
  id: number
  name: string
  color: string
  uids: string[]
}

export interface Discovered {
  name: string
  kind: 'connect' | 'pairing' | 'legacy'
  host: string
  port: number
  /** 发现来源：本机 mDNS、adb server，或两路都发现 */
  source: 'mdns' | 'adb' | 'mdns+adb'
  connected: boolean
  lastSeen: number
}

export interface BackupProgress {
  jobId: string
  serial: string
  files: number
  bytes: number
  current: string
  status: 'running' | 'done' | 'failed' | 'cancelled'
  error: string | null
  dest: string
}

export interface SessionInfo {
  id: string
  serial: string
  deviceName: string
  codec: string
  width: number
  height: number
}

export type ControlMsg =
  | { type: 'key'; action: number; keycode: number; repeat: number; metastate: number }
  | { type: 'text'; text: string }
  | { type: 'touch'; action: number; x: number; y: number; width: number; height: number; pressure: number }
  | { type: 'scroll'; x: number; y: number; width: number; height: number; hscroll: number; vscroll: number }
  | { type: 'backOrScreenOn'; action: number }
  | { type: 'expandNotificationPanel' }
  | { type: 'expandSettingsPanel' }
  | { type: 'collapsePanels' }
  | { type: 'setDisplayPower'; on: boolean }
  | { type: 'rotateDevice' }

export const api = {
  // 系统 / platform-tools
  getDashboard: () => invoke<Dashboard>('get_dashboard'),
  checkPlatformToolsLatest: () => invoke<string>('check_platform_tools_latest'),
  downloadPlatformTools: () => invoke<ToolInfo>('download_platform_tools'),
  usePlatformTools: (source: AdbSource) => invoke<Dashboard>('use_platform_tools', { source }),
  deletePlatformTools: () => invoke<Dashboard>('delete_platform_tools'),
  restartAdbServer: () => invoke<number>('restart_adb_server'),
  getAdbStatus: () => invoke<AdbStatus>('get_adb_status'),
  downloadScrcpyServer: () => invoke<string>('download_scrcpy_server'),
  checkScrcpyLatest: () => invoke<string>('check_scrcpy_latest'),
  /** version 为 null 时恢复内置版本 */
  useScrcpyVersion: (version: string | null) => invoke<Dashboard>('use_scrcpy_version', { version }),
  getSettings: () => invoke<Settings>('get_settings'),
  saveSettings: (settings: Settings) => invoke<Settings>('save_settings', { settings }),

  // 设备
  listDevices: () => invoke<DeviceView[]>('list_devices'),
  setDeviceNote: (uid: string, alias: string, note: string) => invoke<void>('set_device_note', { uid, alias, note }),
  removeDevice: (serial: string | null, uid: string | null) => invoke<void>('remove_device', { serial, uid }),
  refreshScreenshot: (serial: string) => invoke<void>('refresh_screenshot', { serial }),
  saveScreenshot: (serial: string) => invoke<string>('save_screenshot', { serial }),
  openScreenshot: (path: string) => invoke<void>('open_screenshot', { path }),
  revealScreenshot: (path: string) => invoke<void>('reveal_screenshot', { path }),
  shutdownDevice: (serial: string) => invoke<string>('shutdown_device', { serial }),
  rebootDevice: (serial: string) => invoke<void>('reboot_device', { serial }),
  connectDevice: (addr: string) => invoke<string>('connect_device', { addr }),
  disconnectDevice: (addr: string) => invoke<string>('disconnect_device', { addr }),
  pairDevice: (addr: string, code: string) => invoke<string>('pair_device', { addr, code }),
  enableWireless: (serial: string) => invoke<string>('enable_wireless', { serial }),

  // 应用
  listApps: (serial: string, includeSystem: boolean) => invoke<AppInfo[]>('list_apps', { serial, includeSystem }),
  uninstallApp: (serial: string, pkg: string) => invoke<string>('uninstall_app', { serial, package: pkg }),
  installApk: (serials: string[], apkPath: string) => invoke<BatchResult[]>('install_apk', { serials, apkPath }),
  /** onProgress：导出进度；total 为 null 表示拿不到安装包大小 */
  exportApp: (serial: string, pkg: string, destDir: string, onProgress: (p: ExportProgress) => void) =>
    invoke<string[]>('export_app', { serial, package: pkg, destDir, onProgress: new Channel(onProgress) }),
  launchApp: (serial: string, pkg: string, activity?: string) =>
    invoke<string>('launch_app', { serial, package: pkg, activity }),
  /** launcher：留空时自动使用的桌面入口，为 null 表示必须指定 Activity */
  listActivities: (serial: string, pkg: string) =>
    invoke<{ launcher: string | null; activities: string[] }>('list_activities', { serial, package: pkg }),
  stopApp: (serial: string, pkg: string) => invoke<string>('stop_app', { serial, package: pkg }),
  freezeApp: (serial: string, pkg: string) => invoke<string>('freeze_app', { serial, package: pkg }),
  unfreezeApp: (serial: string, pkg: string) => invoke<string>('unfreeze_app', { serial, package: pkg }),

  // 文件
  listDir: (serial: string, path: string) => invoke<RemoteEntry[]>('list_dir', { serial, path }),
  /** 携带 taskId 时作为下载任务运行：推送 download:progress 进度，可用 cancelDownload 取消 */
  pullPath: (serial: string, remote: string, localDir: string, taskId?: string) =>
    invoke<string>('pull_path', { serial, remote, localDir, taskId: taskId ?? null }),
  /** 发起系统拖拽（仅 macOS），松手后由后端创建下载任务；返回 false 表示鼠标已松开、未发起 */
  startFileDrag: (entries: DragEntry[]) => invoke<boolean>('start_file_drag', { entries }),
  cancelDownload: (taskId: string) => invoke<void>('cancel_download', { taskId }),
  revealDownload: (taskId: string) => invoke<void>('reveal_download', { taskId }),
  /** 上传文件或文件夹；携带 taskId 时可用 cancelDownload 取消 */
  pushFile: (
    serial: string,
    localPath: string,
    remoteDir: string,
    taskId: string,
    onProgress: (p: UploadProgress) => void,
  ) =>
    invoke<string>('push_file', { serial, localPath, remoteDir, taskId, onProgress: new Channel(onProgress) }),
  /** 原目录内重命名；目标名称已存在时报错，不覆盖 */
  renamePath: (serial: string, path: string, newName: string) =>
    invoke<void>('rename_path', { serial, path, newName }),
  deletePath: (serial: string, path: string) => invoke<void>('delete_path', { serial, path }),
  makeDir: (serial: string, path: string) => invoke<void>('make_dir', { serial, path }),
  startBackup: (serials: string[], paths: string[], useAgent: boolean) =>
    invoke<string>('start_backup', { serials, paths, useAgent }),
  cancelBackup: (jobId: string) => invoke<void>('cancel_backup', { jobId }),
  agentAvailable: () => invoke<boolean>('agent_available'),

  // 任务
  listTasks: () => invoke<Task[]>('list_tasks'),
  saveTask: (task: Task) => invoke<number>('save_task', { task }),
  deleteTask: (id: number) => invoke<void>('delete_task', { id }),
  setTaskEnabled: (id: number, enabled: boolean) => invoke<void>('set_task_enabled', { id, enabled }),
  runTaskNow: (id: number) => invoke<TaskRun>('run_task_now', { id }),
  listTaskRuns: (limit = 100) => invoke<TaskRun[]>('list_task_runs', { limit }),
  batchRun: (serials: string[], action: TaskAction) => invoke<BatchResult[]>('batch_run', { serials, action }),
  previewCron: (cron: string) => invoke<number[]>('preview_cron', { cron }),
  /** 在单台设备上试运行步骤，不写执行记录 */
  testTaskSteps: (serial: string, steps: TaskStep[]) => invoke<DeviceRunResult>('test_task_steps', { serial, steps }),
  /** 设备原分辨率截图（PNG 二进制），用于拾取坐标 */
  captureScreen: (serial: string) => invoke<ArrayBuffer>('capture_screen', { serial }),
  listRunningTasks: () => invoke<number[]>('list_running_tasks'),

  // 分组：修改类接口返回最新的完整分组列表
  listGroups: () => invoke<DeviceGroup[]>('list_groups'),
  saveGroup: (id: number, name: string, color: string) => invoke<DeviceGroup[]>('save_group', { id, name, color }),
  deleteGroup: (id: number) => invoke<DeviceGroup[]>('delete_group', { id }),
  addGroupMembers: (groupId: number, uids: string[]) =>
    invoke<DeviceGroup[]>('add_group_members', { groupId, uids }),
  removeGroupMembers: (groupId: number, uids: string[]) =>
    invoke<DeviceGroup[]>('remove_group_members', { groupId, uids }),

  // 发现
  listDiscovered: () => invoke<Discovered[]>('list_discovered'),

  // scrcpy
  scrcpyStart: (serial: string, onVideo: Channel<ArrayBuffer>) =>
    invoke<SessionInfo>('scrcpy_start', { serial, onVideo }),
  scrcpyControl: (sessionId: string, msg: ControlMsg) => invoke<void>('scrcpy_control', { sessionId, msg }),
  scrcpyStop: (sessionId: string) => invoke<void>('scrcpy_stop', { sessionId }),
}

export function errText(e: unknown): string {
  return typeof e === 'string' ? e : e instanceof Error ? e.message : JSON.stringify(e)
}
