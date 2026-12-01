//! 下载时保留文件时间。
//! - 修改时间：sync 协议 STAT/LIST 直接给出（秒级），原样写回本地文件与目录。
//! - 创建时间：Android 的 FUSE 共享存储不暴露 birth time（`stat %W` 为 `?`），
//!   退而查询 MediaStore：照片/视频取 `datetaken`，其他取 `date_added`；查不到则用修改时间。
//!   结果取与修改时间的较小值（MTP 拷入的文件 date_added 晚于 mtime，创建时间不应晚于修改时间）。
//!   本地写入创建时间仅 macOS / Windows 支持，其他平台只保留修改时间。

use std::collections::HashMap;
use std::fs::{File, FileTimes};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::adb::{sh_quote, AdbClient};

/// 共享存储的各种别名统一为 MediaStore `_data` 使用的 /storage/emulated/0 形式
fn storage_path(p: &str) -> Option<String> {
    const ALIASES: [&str; 4] = ["/sdcard", "/mnt/sdcard", "/storage/self/primary", "/storage/emulated/0"];
    let p = p.trim_end_matches('/');
    ALIASES.iter().find_map(|a| {
        let rest = p.strip_prefix(a)?;
        (rest.is_empty() || rest.starts_with('/')).then(|| format!("/storage/emulated/0{rest}"))
    })
}

/// 查询 `root`（文件或目录子树）在 MediaStore 中的创建时间，key 为远端路径（与 `root` 同一前缀形式）。
/// 不在共享存储、查询失败时返回空表，调用方回退到修改时间。
pub async fn media_created(adb: &AdbClient, serial: &str, root: &str) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let Some(storage_root) = storage_path(root) else { return out };
    let lit = storage_root.replace('\'', "''");
    let where_ = format!("_data='{lit}' OR _data LIKE '{lit}/%'");
    // _data 放在最后：路径里可能含 ", "，按字段前缀切分时只剩它在末尾
    let cmd = format!(
        "content query --uri content://media/external/file --projection date_added:datetaken:_data --where {}",
        sh_quote(&where_)
    );
    let Ok(text) = adb.shell(serial, &cmd).await else { return out };
    let root_trim = root.trim_end_matches('/');
    for line in text.lines() {
        let Some(rest) = line.split_once("date_added=").map(|(_, r)| r) else { continue };
        let Some((added, rest)) = rest.split_once(", datetaken=") else { continue };
        let Some((taken, data)) = rest.split_once(", _data=") else { continue };
        let created = match taken.parse::<i64>() {
            Ok(ms) if ms > 0 => ms / 1000,
            _ => match added.parse::<i64>() {
                Ok(s) if s > 0 => s,
                _ => continue,
            },
        };
        // 换回调用方的路径前缀，便于按远端路径查表
        if let Some(rel) = data.strip_prefix(&storage_root) {
            out.insert(format!("{root_trim}{rel}"), created);
        }
    }
    out
}

/// 写入本地文件/目录的修改时间与（尽可能的）创建时间；失败只记日志，不影响下载结果。
pub fn apply(path: &Path, mtime: i64, created: Option<i64>) {
    let to_time = |s: i64| UNIX_EPOCH + Duration::from_secs(s.max(0) as u64);
    let modified = to_time(mtime);
    let created = to_time(created.map_or(mtime, |c| c.min(mtime)));
    #[allow(unused_mut)]
    let mut times = FileTimes::new().set_modified(modified).set_accessed(SystemTime::now());
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::FileTimesExt;
        times = times.set_created(created);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(created);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = created;

    let res = open_for_times(path).and_then(|f| f.set_times(times));
    if let Err(e) = res {
        tracing::debug!("设置文件时间失败 {}: {e}", path.display());
    }
}

/// 设置时间需要写权限句柄；目录在 Windows 上需 FILE_FLAG_BACKUP_SEMANTICS 才能打开
fn open_for_times(path: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new().write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)
    }
    #[cfg(not(windows))]
    {
        if path.is_dir() {
            File::open(path)
        } else {
            std::fs::OpenOptions::new().write(true).open(path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_path_aliases() {
        assert_eq!(storage_path("/sdcard/DCIM").as_deref(), Some("/storage/emulated/0/DCIM"));
        assert_eq!(storage_path("/sdcard").as_deref(), Some("/storage/emulated/0"));
        assert_eq!(storage_path("/storage/self/primary/a b/").as_deref(), Some("/storage/emulated/0/a b"));
        assert_eq!(storage_path("/sdcardx/a"), None);
        assert_eq!(storage_path("/data/local/tmp"), None);
    }

    #[test]
    fn apply_sets_modified_and_created() {
        let dir = std::env::temp_dir().join(format!("mdroids-ft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.txt");
        std::fs::write(&f, b"x").unwrap();
        apply(&f, 1_700_000_000, Some(1_600_000_000));
        let m = std::fs::metadata(&f).unwrap();
        let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(secs(m.modified().unwrap()), 1_700_000_000);
        #[cfg(any(target_os = "macos", windows))]
        assert_eq!(secs(m.created().unwrap()), 1_600_000_000);
        // 创建时间晚于修改时间时按修改时间写入
        apply(&f, 1_700_000_000, Some(1_800_000_000));
        #[cfg(any(target_os = "macos", windows))]
        assert_eq!(secs(std::fs::metadata(&f).unwrap().created().unwrap()), 1_700_000_000);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 真机验证：MDROIDS_TEST_SERIAL=<serial> MDROIDS_TEST_FILE=/sdcard/... cargo test -- --ignored real_device
    #[tokio::test]
    #[ignore]
    async fn real_device_pull_keeps_times() {
        let serial = std::env::var("MDROIDS_TEST_SERIAL").expect("MDROIDS_TEST_SERIAL");
        let remote = std::env::var("MDROIDS_TEST_FILE").expect("MDROIDS_TEST_FILE");
        let adb = AdbClient::default();
        let created = media_created(&adb, &serial, &remote).await;
        let mut sync = adb.sync(&serial).await.unwrap();
        let (_, _, mtime) = sync.stat(&remote).await.unwrap();
        let local = std::env::temp_dir().join(format!("mdroids-real-{}", std::process::id()));
        let mut file = tokio::fs::File::create(&local).await.unwrap();
        sync.pull(&remote, &mut file, |_| {}).await.unwrap();
        drop(file);
        let c = created.get(&remote).copied();
        apply(&local, mtime as i64, c);
        let m = std::fs::metadata(&local).unwrap();
        let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        println!(
            "remote mtime={mtime} media_created={c:?} local modified={} created={}",
            secs(m.modified().unwrap()),
            secs(m.created().unwrap())
        );
        assert_eq!(secs(m.modified().unwrap()), mtime as i64);
        std::fs::remove_file(&local).unwrap();
    }
}
