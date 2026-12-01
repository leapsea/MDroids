//! `screencap` 原始帧解析与编码。
//!
//! 设备端 `screencap -p` 要在设备 CPU 上做 PNG 压缩，低端电视盒子上单次就要 2～3 秒；
//! 改为输出原始像素并用 `gzip -1` 快速压缩（实测 PrismPlus 4K TV：端到端 3.4s → 1.65s），
//! 在电脑端解压、解析后再编码 PNG / 缩略图。
//!
//! 原始帧格式（小端）：`[w u32][h u32][format u32]([dataspace u32])[像素...]`，
//! Android 9 及以下头部 12 字节，10 起 16 字节；部分 ROM 还会往 stdout 输出调试文字，
//! 可能在帧前（`screencap -p` 时实测在前），也可能在帧后（原始帧时实测在末尾，进程退出才刷出）。
//! 因此不假定固定偏移：枚举头部位置与长度，要求「头部 + 宽 × 高 × 每像素字节数」恰好放得下，
//! 且帧前、帧后多出的字节都是可打印文本——12 / 16 字节头部的歧义也由此排除（错位时尾部会是像素数据）。

use std::io::{Cursor, Read};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ImageEncoder, RgbImage};

/// 设备端取原始帧的命令：stderr 丢弃，避免错误文字混进压缩流
pub const RAW_GZIP_CMD: &str = "screencap 2>/dev/null | gzip -1";

/// 帧前 / 帧后允许出现的厂商调试文字长度上限（实测 64 字节，留足余量）
const MAX_PREFIX: usize = 4096;
/// 宽高合法范围上限，排除前缀文字被误读成头部
const MAX_DIM: u32 = 16384;

/// Android PixelFormat → 每像素字节数；不支持的格式返回 None
fn bytes_per_pixel(format: u32) -> Option<usize> {
    match format {
        1 | 2 | 5 => Some(4), // RGBA_8888 / RGBX_8888 / BGRA_8888
        3 => Some(3),         // RGB_888
        4 => Some(2),         // RGB_565
        _ => None,
    }
}

/// 厂商调试文字：可打印 ASCII 或空白；空串也算
fn is_text(d: &[u8]) -> bool {
    d.iter().all(|&b| (0x20..=0x7e).contains(&b) || matches!(b, b'\n' | b'\r' | b'\t'))
}

fn u32_le(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// 解压 `gzip -1` 输出；失败说明设备没有 gzip 或输出被污染
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(data.len() * 4);
    flate2::read::GzDecoder::new(data).read_to_end(&mut out).map_err(|e| format!("gzip 解压失败: {e}"))?;
    Ok(out)
}

/// 解析原始帧为 RGB 图像（丢弃 alpha：截图不需要透明度，PNG 更小、编码更快）
pub fn parse_raw(data: &[u8]) -> Result<RgbImage, String> {
    for off in 0..data.len().min(MAX_PREFIX) {
        if !is_text(&data[..off]) {
            // 帧前文字一旦出现非文本字节，更靠后的偏移也不可能合法
            break;
        }
        for header in [16usize, 12] {
            if off + header > data.len() {
                continue;
            }
            let (w, h, format) = (u32_le(data, off), u32_le(data, off + 4), u32_le(data, off + 8));
            let Some(bpp) = bytes_per_pixel(format) else { continue };
            if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
                continue;
            }
            let end = off + header + w as usize * h as usize * bpp;
            if end > data.len() || data.len() - end > MAX_PREFIX || !is_text(&data[end..]) {
                continue;
            }
            if off > 0 || end < data.len() {
                let junk = [&data[..off], &data[end..]].concat();
                tracing::debug!("原始截图附带调试文字 {} 字节: {}", junk.len(), String::from_utf8_lossy(&junk).trim());
            }
            return Ok(to_rgb(&data[off + header..end], w, h, format));
        }
    }
    let head = String::from_utf8_lossy(&data[..data.len().min(120)]).trim().to_string();
    Err(format!("无法识别原始截图格式（{} 字节，开头：{head}）", data.len()))
}

/*
 * 历史实现：只考虑帧前文字、要求帧后无多余字节；PrismPlus TV 的调试文字实际出现在帧后，导致无法识别。
 * pub fn parse_raw(data: &[u8]) -> Result<RgbImage, String> {
 *     for off in 0..data.len().min(MAX_PREFIX) {
 *         for header in [16usize, 12] {
 *             ...
 *             if off + header + w as usize * h as usize * bpp != data.len() {
 *                 continue;
 *             }
 *             return Ok(to_rgb(&data[off + header..], w, h, format));
 *         }
 *     }
 *     ...
 * }
 */

fn to_rgb(px: &[u8], w: u32, h: u32, format: u32) -> RgbImage {
    let mut out = Vec::with_capacity(w as usize * h as usize * 3);
    match format {
        1 | 2 => px.chunks_exact(4).for_each(|p| out.extend_from_slice(&p[..3])),
        5 => px.chunks_exact(4).for_each(|p| out.extend_from_slice(&[p[2], p[1], p[0]])),
        3 => out.extend_from_slice(px),
        // RGB_565 小端：rrrrrggg gggbbbbb，扩展到 8 位时高位复制到低位以保证纯白为 255
        _ => px.chunks_exact(2).for_each(|p| {
            let v = u16::from_le_bytes([p[0], p[1]]);
            let (r, g, b) = ((v >> 11) & 0x1f, (v >> 5) & 0x3f, v & 0x1f);
            out.extend_from_slice(&[(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]);
        }),
    }
    RgbImage::from_raw(w, h, out).expect("像素长度已在解析时校验")
}

/// 编码 PNG：用快速压缩档，体积比设备端 PNG 略大，但电脑端编码耗时远低于设备端
pub fn encode_png(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    PngEncoder::new_with_quality(Cursor::new(&mut out), CompressionType::Fast, FilterType::Adaptive)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("PNG 编码失败: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(header: usize, w: u32, h: u32, format: u32, px: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&w.to_le_bytes());
        d.extend_from_slice(&h.to_le_bytes());
        d.extend_from_slice(&format.to_le_bytes());
        if header == 16 {
            d.extend_from_slice(&0u32.to_le_bytes());
        }
        d.extend_from_slice(px);
        d
    }

    #[test]
    fn parses_android10_header_with_vendor_prefix() {
        // 2x1 RGBA：红、蓝；前面带 PrismPlus ROM 的调试文字
        let body = frame(16, 2, 1, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
        let data = [b"Init wrapper sys mutex successful. Pid:2894\nopen mma dev failed\n".as_slice(), &body].concat();
        let img = parse_raw(&data).unwrap();
        assert_eq!(img.dimensions(), (2, 1));
        assert_eq!(img.as_raw(), &[255, 0, 0, 0, 0, 255]);
    }

    #[test]
    fn parses_vendor_suffix_and_resolves_header_length() {
        // 真机情况：调试文字在帧后；16 字节头若被当成 12 字节，尾部会混入像素字节而被排除
        let body = frame(16, 2, 1, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
        let data = [body.as_slice(), b"Init wrapper sys mutex successful. Pid:2894\nopen mma dev failed\n"].concat();
        let img = parse_raw(&data).unwrap();
        assert_eq!(img.as_raw(), &[255, 0, 0, 0, 0, 255]);
    }

    #[test]
    fn parses_legacy_12_byte_header_and_formats() {
        // BGRA → RGB
        let img = parse_raw(&frame(12, 1, 1, 5, &[10, 20, 30, 255])).unwrap();
        assert_eq!(img.as_raw(), &[30, 20, 10]);
        // RGB_565 纯白
        let img = parse_raw(&frame(16, 1, 1, 4, &[0xff, 0xff])).unwrap();
        assert_eq!(img.as_raw(), &[255, 255, 255]);
    }

    #[test]
    fn rejects_garbage_and_roundtrips_gzip() {
        assert!(parse_raw(b"/system/bin/sh: gzip: not found").is_err());
        assert!(gunzip(b"not gzip").is_err());
        let body = frame(16, 1, 1, 2, &[1, 2, 3, 0]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &body).unwrap();
        let img = parse_raw(&gunzip(&gz.finish().unwrap()).unwrap()).unwrap();
        assert_eq!(img.as_raw(), &[1, 2, 3]);
        assert!(encode_png(&img).unwrap().starts_with(b"\x89PNG"));
    }
}

/// 真机数据验证（默认忽略）：先抓一帧 `adb exec-out 'screencap 2>/dev/null | gzip -1' > frame.gz`，
/// 再运行 `MDROIDS_RAW_GZ=frame.gz cargo test raw_frame_from_device -- --ignored --nocapture`。
#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    #[ignore]
    fn raw_frame_from_device() {
        let path = std::env::var("MDROIDS_RAW_GZ").expect("设置 MDROIDS_RAW_GZ 为抓取的 gzip 文件");
        let gz = std::fs::read(path).unwrap();
        let t = std::time::Instant::now();
        let img = parse_raw(&gunzip(&gz).unwrap()).unwrap();
        let parsed = t.elapsed();
        let png = encode_png(&img).unwrap();
        // 可选：MDROIDS_PNG_OUT 指定路径时写出 PNG，便于目视核对颜色通道顺序
        if let Ok(out) = std::env::var("MDROIDS_PNG_OUT") {
            std::fs::write(out, &png).unwrap();
        }
        println!(
            "{}x{} 解压解析 {} ms / PNG 编码 {} ms（{} KB）",
            img.width(),
            img.height(),
            parsed.as_millis(),
            (t.elapsed() - parsed).as_millis(),
            png.len() / 1024
        );
    }
}
