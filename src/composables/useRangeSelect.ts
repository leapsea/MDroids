import { ref, toValue, type MaybeRefOrGetter, type Ref } from 'vue'

/**
 * 勾选框的 Shift 范围选择，行为与系统文件管理器 / 邮箱列表一致：
 * - 普通点击：切换该项，并记为锚点；
 * - 按住 Shift 点击：锚点到该项之间（含两端）全部设为该项点击后的状态，锚点不变，可连续调整范围。
 * 范围按 `order`（当前显示顺序，已排序、已筛选）计算；锚点不在当前列表中时按普通点击处理。
 *
 * @param checked 已勾选项的 key 集合（整体替换以触发更新）
 * @param order 当前显示顺序的 key 列表
 */
export function useRangeSelect(checked: Ref<Set<string>>, order: MaybeRefOrGetter<string[]>) {
  const anchor = ref<string | null>(null)

  function click(key: string, ev: MouseEvent) {
    const s = new Set(checked.value)
    const on = !s.has(key)
    const keys = toValue(order)
    const from = anchor.value === null ? -1 : keys.indexOf(anchor.value)
    const to = keys.indexOf(key)
    if (ev.shiftKey && from >= 0 && to >= 0) {
      const [a, b] = from < to ? [from, to] : [to, from]
      for (const k of keys.slice(a, b + 1)) on ? s.add(k) : s.delete(k)
    } else {
      on ? s.add(key) : s.delete(key)
      anchor.value = key
    }
    checked.value = s
  }

  /** 列表内容变化（换目录、改筛选）后清除锚点 */
  function reset() {
    anchor.value = null
  }

  return { anchor, click, reset }
}
