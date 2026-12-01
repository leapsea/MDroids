/**
 * 任务编排的共享定义：行为目录、描述文案、步骤与任务模板。
 * 定时任务页、任务编辑器、设备定时弹窗共用。
 */
import type { KeyName, Task, TaskAction, TaskStep } from '../api'

/** 行为分组：添加步骤菜单按此分组展示 */
export type ActionGroup = '应用' | '交互' | '流程' | '设备'

/** 行为目录：value 为 TaskAction.type，hint 显示在添加菜单中帮助选择 */
export const ACTION_TYPES: { value: TaskAction['type']; label: string; group: ActionGroup; hint: string }[] = [
  { value: 'launchApp', label: '打开 App', group: '应用', hint: '按包名启动，可指定 Activity' },
  { value: 'stopApp', label: '关闭 App', group: '应用', hint: '强制停止应用进程' },
  { value: 'installApk', label: '安装 APK', group: '应用', hint: '从本机路径安装' },
  { value: 'tap', label: '点击坐标', group: '交互', hint: '在截图上点选位置' },
  { value: 'swipe', label: '滑动', group: '交互', hint: '起止点相同时可当长按' },
  { value: 'key', label: '按键', group: '交互', hint: '返回 / 主页 / 电源 / 音量 / 唤醒' },
  { value: 'inputText', label: '输入文本', group: '交互', hint: '仅英文、数字与符号' },
  { value: 'delay', label: '延迟', group: '流程', hint: '在指定范围内随机等待' },
  { value: 'waitBoot', label: '等待开机完成', group: '流程', hint: '判定系统真正就绪，可设超时' },
  { value: 'shell', label: '执行 shell', group: '流程', hint: '任意 adb shell 命令' },
  { value: 'screenshot', label: '截图', group: '设备', hint: '保存原图到 图片/MDroids' },
  { value: 'reboot', label: '重启', group: '设备', hint: '之后通常接「等待开机完成」' },
  { value: 'shutdown', label: '关机', group: '设备', hint: '之后的步骤将无法执行' },
]
/* 单行为模型的动作列表（已由上方带分组的行为目录取代）：
export const ACTION_TYPES: { value: TaskAction['type']; label: string }[] = [
  { value: 'reboot', label: '重启' },
  { value: 'launchApp', label: '启动应用' },
  { value: 'stopApp', label: '停止应用' },
  { value: 'shell', label: '执行 shell 命令' },
  { value: 'installApk', label: '安装 APK' },
  { value: 'shutdown', label: '关机' },
]
*/

/** 按键选项 */
export const KEY_OPTIONS: { value: KeyName; label: string }[] = [
  { value: 'back', label: '返回' },
  { value: 'home', label: '主页' },
  { value: 'appSwitch', label: '多任务' },
  { value: 'menu', label: '菜单' },
  { value: 'enter', label: '回车' },
  { value: 'power', label: '电源' },
  { value: 'wakeup', label: '唤醒屏幕' },
  { value: 'volumeUp', label: '音量 +' },
  { value: 'volumeDown', label: '音量 -' },
]

/** 「等待开机完成」默认超时（秒） */
export const DEFAULT_BOOT_TIMEOUT = 180

/** 行为类型的中文名 */
export function actionLabel(type: TaskAction['type']): string {
  return ACTION_TYPES.find((a) => a.value === type)?.label ?? type
}

/** 单个行为的一句话描述 */
export function describeAction(a: TaskAction): string {
  switch (a.type) {
    case 'launchApp':
      return a.activity ? `打开 ${a.package}/${a.activity.replace(`${a.package}/`, '')}` : `打开 ${a.package}`
    case 'stopApp':
      return `关闭 ${a.package}`
    case 'shell':
      return `shell: ${a.command}`
    case 'installApk':
      return `安装 ${a.path.split(/[\\/]/).pop()}`
    case 'reboot':
      return '重启'
    case 'shutdown':
      return '关机'
    case 'delay':
      // 区间退化为单点时按固定延迟展示
      return a.maxSecs > a.minSecs ? `延迟 ${a.minSecs}–${a.maxSecs}s` : `延迟 ${a.minSecs}s`
    // return `延迟 ${a.secs}s`
    case 'tap':
      return `点击 (${a.x}, ${a.y})`
    case 'swipe':
      return `滑动 (${a.x1}, ${a.y1})→(${a.x2}, ${a.y2})`
    case 'key':
      return `按键 ${KEY_OPTIONS.find((k) => k.value === a.key)?.label ?? a.key}`
    case 'inputText':
      return `输入「${a.text}」`
    case 'waitBoot':
      return `等待开机（${a.timeoutSecs}s）`
    case 'screenshot':
      return '截图'
  }
}

/**
 * 步骤列表摘要：前 max 步用箭头连接，其余以「+N」表示。
 * 用于任务列表、设备定时弹窗等单行展示。
 */
export function describeSteps(steps: TaskStep[], max = 3): string {
  if (!steps.length) return '（无步骤）'
  const head = steps.slice(0, max).map((s) => describeAction(s.action)).join(' → ')
  return steps.length > max ? `${head} +${steps.length - max}` : head
}

/** 生成步骤 id（仅前端用作列表 key） */
export function stepId(): string {
  return crypto.randomUUID()
}

/** 某类行为的默认参数 */
export function defaultAction(type: TaskAction['type']): TaskAction {
  switch (type) {
    case 'launchApp':
    case 'stopApp':
      return { type, package: '' }
    case 'shell':
      return { type, command: '' }
    case 'installApk':
      return { type, path: '' }
    case 'delay':
      return { type, minSecs: 2, maxSecs: 5 }
    // return { type, secs: 3 }
    case 'tap':
      return { type, x: 0, y: 0 }
    case 'swipe':
      return { type, x1: 0, y1: 0, x2: 0, y2: 0, durationMs: 300 }
    case 'key':
      return { type, key: 'home' }
    case 'inputText':
      return { type, text: '' }
    case 'waitBoot':
      return { type, timeoutSecs: DEFAULT_BOOT_TIMEOUT, requireLauncher: false }
    default:
      return { type }
  }
}

/** 新步骤 */
export function newStep(action: TaskAction): TaskStep {
  return { id: stepId(), action, continueOnError: false }
}

/** 新任务模板；uid 给定时目标固定为该设备 */
export function newTask(partial: Partial<Task> = {}, uid?: string): Task {
  return {
    id: 0,
    name: '',
    cron: '0 4 * * *',
    steps: [newStep({ type: 'reboot' })],
    targets: uid ? { all: false, uids: [uid], groupIds: [] } : { all: true, uids: [], groupIds: [] },
    enabled: true,
    lastRunAt: null,
    nextRunAt: null,
    ...partial,
  }
}

/**
 * 复制任务：深拷贝步骤、目标与执行时间，作为新任务（id 为 0）交给编辑器。
 * 步骤重新生成 id（列表 key 不能与原任务共用）；执行状态清空；名称追加「副本」便于区分，
 * 原名称为空（自动命名）时保持为空，保存时按新内容重新命名。
 */
export function copyTask(t: Task): Task {
  const c: Task = JSON.parse(JSON.stringify(t))
  return {
    ...c,
    id: 0,
    name: c.name ? `${c.name} 副本` : '',
    steps: c.steps.map((s) => ({ ...s, id: stepId() })),
    lastRunAt: null,
    nextRunAt: null,
  }
}
