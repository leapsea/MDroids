// scrcpy H.264 视频播放：后端经 Tauri Channel 推送二进制消息，WebCodecs 硬解后绘制到 canvas。
// 消息格式：[0x01][pts_flags u64 BE][Annex-B 数据] / [0x02] 会话结束
// pts_flags 按 scrcpy-server v5 定义：第 63 位为 session 标志（后端已过滤），62 位配置包，61 位关键帧

const FLAG_CONFIG = 1n << 62n
const FLAG_KEY = 1n << 61n
const PTS_MASK = FLAG_KEY - 1n

function hex2(n: number) {
  return n.toString(16).padStart(2, '0')
}

/** 从 SPS 中解析 avc1.PPCCLL 编码字符串 */
function codecFromConfig(data: Uint8Array): string {
  for (let i = 0; i + 4 < data.length; i++) {
    const sc3 = data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1
    if (!sc3) continue
    const nal = data[i + 3]
    if ((nal & 0x1f) === 7) {
      return `avc1.${hex2(data[i + 4])}${hex2(data[i + 5])}${hex2(data[i + 6])}`
    }
  }
  return 'avc1.42E01F'
}

function concat(a: Uint8Array, b: Uint8Array) {
  const out = new Uint8Array(a.length + b.length)
  out.set(a, 0)
  out.set(b, a.length)
  return out
}

export class ScrcpyPlayer {
  width = 0
  height = 0
  onSize?: (w: number, h: number) => void
  onEnd?: () => void
  onError?: (msg: string) => void

  private decoder: VideoDecoder | null = null
  private config: Uint8Array | null = null
  private needKey = true
  private ctx: CanvasRenderingContext2D

  constructor(private canvas: HTMLCanvasElement) {
    this.ctx = canvas.getContext('2d', { alpha: false })!
  }

  static supported() {
    return typeof window.VideoDecoder === 'function'
  }

  push(raw: ArrayBuffer | number[]) {
    const u8 = raw instanceof ArrayBuffer ? new Uint8Array(raw) : Uint8Array.from(raw)
    if (u8[0] === 2) {
      this.onEnd?.()
      return
    }
    if (u8[0] !== 1 || u8.length < 9) return
    const ptsFlags = new DataView(u8.buffer, u8.byteOffset + 1, 8).getBigUint64(0)
    const data = u8.subarray(9)

    if (ptsFlags & FLAG_CONFIG) {
      this.config = data.slice()
      this.configure(codecFromConfig(this.config))
      return
    }
    if (!this.decoder || this.decoder.state !== 'configured') return
    const isKey = (ptsFlags & FLAG_KEY) !== 0n
    if (this.needKey && !isKey) return
    this.needKey = false

    // Annex-B 模式下关键帧前附带 SPS/PPS，解码器重新配置后也能立即出图
    const payload = isKey && this.config ? concat(this.config, data) : data
    // 积压过多时丢弃非关键帧以控制延迟
    if (!isKey && this.decoder.decodeQueueSize > 8) return
    try {
      this.decoder.decode(
        new EncodedVideoChunk({ type: isKey ? 'key' : 'delta', timestamp: Number(ptsFlags & PTS_MASK), data: payload }),
      )
    } catch (e) {
      this.onError?.(String(e))
      this.needKey = true
    }
  }

  private configure(codec: string) {
    if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    this.needKey = true
    this.decoder = new VideoDecoder({
      output: (frame) => this.draw(frame),
      error: (e) => {
        this.onError?.(e.message)
        this.needKey = true
      },
    })
    this.decoder.configure({ codec, optimizeForLatency: true })
  }

  private draw(frame: VideoFrame) {
    const w = frame.displayWidth
    const h = frame.displayHeight
    if (w !== this.width || h !== this.height) {
      this.width = w
      this.height = h
      this.canvas.width = w
      this.canvas.height = h
      this.onSize?.(w, h)
    }
    this.ctx.drawImage(frame, 0, 0, w, h)
    frame.close()
  }

  close() {
    if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    this.decoder = null
  }
}
