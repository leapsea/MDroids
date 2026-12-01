/** 手机端（POSIX）路径工具：文件管理页与目录选择弹窗共用 */

/** 常用位置：用于快速跳转，避免手动输入路径 */
export const QUICK_DIRS = [
  { label: '内部存储', path: '/sdcard' },
  { label: '相机', path: '/sdcard/DCIM' },
  { label: '图片', path: '/sdcard/Pictures' },
  { label: '下载', path: '/sdcard/Download' },
  { label: '文档', path: '/sdcard/Documents' },
  { label: '应用数据', path: '/sdcard/Android/data' },
  { label: '临时目录', path: '/data/local/tmp' },
  { label: '根目录', path: '/' },
]

export function joinPath(dir: string, name: string) {
  return dir === '/' ? `/${name}` : `${dir}/${name}`
}

export function parentPath(p: string) {
  const parts = p.split('/').filter(Boolean)
  parts.pop()
  return '/' + parts.join('/')
}

/** 面包屑：根 + 每一级目录 */
export function crumbsOf(p: string) {
  const parts = p.split('/').filter(Boolean)
  return [{ name: '/', path: '/' }, ...parts.map((n, i) => ({ name: n, path: '/' + parts.slice(0, i + 1).join('/') }))]
}
