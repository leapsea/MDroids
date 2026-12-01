import { computed, reactive, ref, toValue, watch, type MaybeRefOrGetter } from 'vue'

/** 表格列定义 */
export interface Column<T> {
  key: string
  label: string
  /** 默认宽度（px），同时作为按窗口宽度分配空间时的比例权重 */
  width: number
  /** 主列（通常是名称列）：其他列都被拖动过时，剩余空间交给它 */
  flex?: boolean
  /** 提供取值函数即可排序 */
  sort?: (row: T) => string | number | null | undefined
  /** 固定宽度：不随窗口缩放、不可拖动（复选框、操作按钮列等按内容定宽的列） */
  fixed?: boolean
  align?: 'left' | 'right'
}

export type SortDir = 'asc' | 'desc'

const MIN_WIDTH = 48
const collator = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' })

function compare(a: unknown, b: unknown) {
  // 空值始终排在最后（与方向无关，由调用方处理）
  if (typeof a === 'number' && typeof b === 'number') return a - b
  return collator.compare(String(a), String(b))
}

/**
 * 表头排序与列宽调整。
 * - 点击表头在「升序 → 降序 → 原始顺序」间循环；
 * - 列宽与排序状态按 id 存入 localStorage（仅本机偏好，读写失败时退回默认）；
 * - pin 用于固定分组（如文件列表目录始终在前），排序只在组内进行。
 */
export function useTable<T>(
  id: string,
  rows: MaybeRefOrGetter<T[]>,
  columns: MaybeRefOrGetter<Column<T>[]>,
  options: { pin?: (row: T) => number; defaultSort?: { key: string; dir: SortDir } } = {},
) {
  const storageKey = `mdroids.table.${id}`
  const saved = (() => {
    try {
      return JSON.parse(localStorage.getItem(storageKey) ?? '{}') as {
        widths?: Record<string, number>
        sortKey?: string | null
        sortDir?: SortDir
      }
    } catch {
      return {}
    }
  })()

  const widths = ref<Record<string, number>>(saved.widths ?? {})
  // 本机未保存过排序偏好时才使用 defaultSort；用户主动切回「原始顺序」（存为 null）会被保留
  const hasSavedSort = 'sortKey' in saved
  const sortKey = ref<string | null>(hasSavedSort ? (saved.sortKey ?? null) : (options.defaultSort?.key ?? null))
  const sortDir = ref<SortDir>(hasSavedSort ? (saved.sortDir ?? 'asc') : (options.defaultSort?.dir ?? 'asc'))

  watch(
    [widths, sortKey, sortDir],
    () => {
      try {
        localStorage.setItem(
          storageKey,
          JSON.stringify({ widths: widths.value, sortKey: sortKey.value, sortDir: sortDir.value }),
        )
      } catch {
        /* 存储不可用时只在本次会话生效 */
      }
    },
    { deep: true },
  )

  const cols = computed(() => toValue(columns))
  /** 表格容器宽度，由 TableHead 通过 ResizeObserver 写入；0 表示尚未测量 */
  const containerWidth = ref(0)

  /**
   * 列宽布局（px），始终铺满容器、随窗口自适应：
   * 1. 固定列（复选框）与用户拖动过的列保持原值；
   * 2. 其余列按默认宽度比例分配容器剩余空间（可放大也可缩小，不低于最小宽度）；
   * 3. 用户拖宽导致总宽超过容器时，其他列不被挤压，超出部分横向滚动；
   *    拖窄空出的宽度补给其他未拖动的列（都拖动过时交给 flex 列），表格右侧不留空白。
   */
  const layout = computed(() => {
    const out: Record<string, number> = {}
    const container = containerWidth.value
    let pinned = 0
    for (const c of cols.value) {
      // 固定列忽略本地保存的宽度（旧版本可能存过拖动值）
      const w = c.fixed ? undefined : widths.value[c.key]
      if (w !== undefined || c.fixed) {
        out[c.key] = w ?? c.width
        pinned += out[c.key]
      }
    }
    // 基准比例按「全部列都是默认宽度」计算，与拖动无关；未测量容器前按默认宽度渲染
    const allFixedDefault = cols.value.reduce((n, c) => n + (c.fixed ? c.width : 0), 0)
    const allFreeDefault = cols.value.reduce((n, c) => n + (c.fixed ? 0 : c.width), 0)
    const baseScale = container && allFreeDefault ? Math.max(0, container - allFixedDefault) / allFreeDefault : 1
    let total = pinned
    for (const c of cols.value) {
      if (out[c.key] !== undefined) continue
      out[c.key] = Math.max(MIN_WIDTH, Math.floor(c.width * baseScale))
      total += out[c.key]
    }
    // 有剩余空间时补给未拖动的列（按默认宽度比例），没有则给 flex 列；取整误差也在这里补齐
    const rest = container - total
    if (container && rest > 0) {
      const free = cols.value.filter((c) => !c.fixed && widths.value[c.key] === undefined)
      const receivers = free.length ? free : cols.value.filter((c) => c.flex)
      const weight = receivers.reduce((n, c) => n + c.width, 0) || 1
      let given = 0
      for (const c of receivers) {
        const add = Math.floor((rest * c.width) / weight)
        out[c.key] += add
        given += add
      }
      const last = receivers.find((c) => c.flex) ?? receivers[receivers.length - 1]
      if (last) out[last.key] += rest - given
    }
    return out
  })
  const widthOf = (c: Column<T>) => layout.value[c.key] ?? c.width
  /** 表格总宽：通常等于容器宽度；用户拖宽时超出部分横向滚动 */
  const totalWidth = computed(() => cols.value.reduce((n, c) => n + widthOf(c), 0))
  // fixed 布局只用于本组件管理的表格，其他 grid-table（如仪表盘）保持自动布局
  const style = computed(() => ({ width: `${totalWidth.value}px`, minWidth: '100%', tableLayout: 'fixed' as const }))

  function toggleSort(c: Column<T>) {
    if (!c.sort) return
    if (sortKey.value !== c.key) {
      sortKey.value = c.key
      sortDir.value = 'asc'
    } else if (sortDir.value === 'asc') {
      sortDir.value = 'desc'
    } else {
      sortKey.value = null
    }
  }

  const sorted = computed(() => {
    const list = [...toValue(rows)]
    const col = cols.value.find((c) => c.key === sortKey.value)
    const pin = options.pin
    if (!col?.sort && !pin) return list
    const dir = sortDir.value === 'asc' ? 1 : -1
    return list.sort((a, b) => {
      if (pin) {
        const p = pin(a) - pin(b)
        if (p) return p
      }
      if (!col?.sort) return 0
      const va = col.sort(a)
      const vb = col.sort(b)
      const na = va === null || va === undefined || va === ''
      const nb = vb === null || vb === undefined || vb === ''
      if (na || nb) return na === nb ? 0 : na ? 1 : -1
      return compare(va, vb) * dir
    })
  })

  /** 拖动表头右缘调整列宽；指针捕获保证拖出表头后仍能跟随 */
  function startResize(e: PointerEvent, c: Column<T>) {
    if (c.fixed) return
    e.preventDefault()
    e.stopPropagation()
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const startX = e.clientX
    // 以当前渲染宽度为起点（自适应后的宽度可能与默认值不同），避免首次拖动时跳变
    const start = widthOf(c)
    const move = (ev: PointerEvent) => {
      widths.value = { ...widths.value, [c.key]: Math.max(MIN_WIDTH, Math.round(start + ev.clientX - startX)) }
    }
    const up = () => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
  }

  /** 双击分隔条恢复默认宽度 */
  function resetWidth(c: Column<T>) {
    const { [c.key]: _, ...rest } = widths.value
    widths.value = rest
  }

  // reactive 包装：模板中可直接访问 t.sorted / t.totalWidth，无需 .value
  return reactive({
    cols,
    sorted,
    sortKey,
    sortDir,
    containerWidth,
    widthOf,
    style,
    toggleSort,
    startResize,
    resetWidth,
  })
}

export type TableState<T> = ReturnType<typeof useTable<T>>
