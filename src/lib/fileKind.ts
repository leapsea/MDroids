/**
 * 文件类型筛选：按扩展名把文件归入常用类别（不读取文件内容，大小写不敏感）。
 * 目录不属于任何类别，由调用方决定是否保留。
 */
export type FileKind = 'image' | 'video' | 'audio' | 'document' | 'archive' | 'apk'

/** 筛选项：顺序即界面上的显示顺序 */
export const FILE_KINDS: { value: FileKind; label: string; exts: string[] }[] = [
  { value: 'image', label: '图片', exts: ['jpg', 'jpeg', 'png', 'gif', 'webp', 'heic', 'heif', 'bmp', 'svg', 'dng', 'tif', 'tiff'] },
  { value: 'video', label: '视频', exts: ['mp4', 'mkv', 'mov', 'avi', '3gp', 'webm', 'flv', 'wmv', 'm4v', 'ts', 'mpg', 'mpeg'] },
  { value: 'audio', label: '音频', exts: ['mp3', 'aac', 'm4a', 'flac', 'wav', 'ogg', 'opus', 'amr', 'wma', 'mid', 'midi', 'ape'] },
  {
    value: 'document',
    label: '文档',
    exts: ['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'md', 'csv', 'rtf', 'epub', 'json', 'xml', 'log'],
  },
  { value: 'archive', label: '压缩包', exts: ['zip', 'rar', '7z', 'tar', 'gz', 'tgz', 'bz2', 'xz'] },
  { value: 'apk', label: '安装包', exts: ['apk', 'apks', 'xapk', 'apkm'] },
]

const KIND_OF_EXT = new Map(FILE_KINDS.flatMap((k) => k.exts.map((e) => [e, k.value] as const)))

/** 文件名对应的类别；没有扩展名或不在列表中时为 null（隐藏文件 .xxx 不算扩展名） */
export function fileKindOf(name: string): FileKind | null {
  const dot = name.lastIndexOf('.')
  if (dot <= 0 || dot === name.length - 1) return null
  return KIND_OF_EXT.get(name.slice(dot + 1).toLowerCase()) ?? null
}
