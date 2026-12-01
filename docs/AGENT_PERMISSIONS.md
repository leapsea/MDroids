# agent 文件访问权限与形态选择

记录 WiFi 备份 agent 为什么采用「adb 推送 + app_process」而不是独立 Android app，以及 root / 非 root 下的处理方式。

## 0. 结论

- WiFi 推送 agent **仍受 Android 文件权限约束**：agent 经 `adb shell` 以 `app_process` 启动（`src-tauri/src/services/agent.rs`），身份是 shell（uid 2000，SELinux `u:r:shell:s0`）。WiFi 只改变传输通道，不改变权限。
- **root 设备**：同一个 agent 改由 `su` 拉起即可获得 uid 0，jar 基本不用改。
- **非 root 设备**：shell 身份已是最大可访问范围。**改成 app 访问范围反而更小**（失去 `Android/data`），因此不做成 app；仅在需要「脱离 adb 常驻」时才考虑配套 app。

## 1. 各身份可访问范围

| 位置 | shell（当前 agent） | app + MANAGE_EXTERNAL_STORAGE | root |
| --- | --- | --- | --- |
| `/sdcard` 普通目录 | ✅ | ✅ | ✅ |
| `/sdcard/Android/data`、`obb` | ✅（Android 11–14 多数设备；个别 ROM 限制） | ❌（Android 11 起对 app 封禁，13 起 SAF 绕过也被堵） | ✅ |
| `/data/local/tmp` | ✅ | ❌ | ✅ |
| 已安装 APK | ✅（`pm path` 定位后读取） | 部分 | ✅ |
| 其他 app 私有数据 `/data/data`、`/data/user/<n>` | ❌ | ❌ | ✅ |
| 系统数据 `/data/system`、`/data/misc` | ❌ | ❌ | ✅ |
| 依赖 adb | 是；重启后需重新拉起 | 否；可开机自启、常驻 | 拉起需 adb，之后同 shell |

## 2. 为什么不设计为 app

1. **文件覆盖面**：app 即使拿到「所有文件访问权限」，也读不到 `Android/data` / `obb`，而这里往往是备份价值最高的目录（应用下载内容、聊天媒体等）。shell 可以读。
2. **私有数据**：app 和 shell 都读不到其他 app 的 `/data/data`，app 形态在这点上没有任何收益。
3. **部署成本**：几十到上百台设备逐台安装、授权「所有文件访问」需要在设备上手动点击；Google Play 对该权限审核严格（侧载不受影响）。agent 方案零安装，推送即用、用完即退。
4. **app 唯一优势是常驻**：不依赖电脑和 adb 连接。当前需求是电脑集中管理，adb 本就在线，该优势用不上。

## 3. root 设备处理

- **检测**：`su -c id` 并设超时（Magisk 首次授权需在手机上点允许，不设超时会卡住）。
- **启动**：`su -mm -c "CLASSPATH=/data/local/tmp/mdroids-agent.jar app_process / com.mdroids.agent.Main <port> <token>"`。
  `-mm`（mount-master）让进程使用全局挂载命名空间，否则部分设备上 `/sdcard` 视图不完整。KernelSU / APatch 写法类似。
- **注意事项**：
  - **FBE 加密**：凭据加密存储（CE）需开机后至少解锁一次才能读取。
  - **数据库一致性**：运行中 app 的 SQLite 直接复制可能损坏。先 `am force-stop <包名>`，或连同 `-wal`、`-shm` 一起复制。
  - **恢复元数据**：恢复私有数据需还原属主 uid/gid、权限位与 SELinux 标签，否则 app 无法读取。`LIST` 应一并返回这些信息（agent 内反射调用 `android.system.Os.stat`）。
  - **安全**：root agent 暴露在网络上风险极高。应只绑定 WiFi 网卡地址或校验来源 IP、token 每次随机且一次性、协议保持只读、默认目录白名单。

## 4. 非 root 设备处理

- **主力**：保持 shell agent。可用 `setsid` 脱离 adb shell 会话，使 USB 断开后继续服务；重启后需经 adb 重新拉起（`adb tcpip` 同样重启失效）。
- **私有数据的有限补充**：
  - `run-as <包名>`：仅对 debuggable app（自研 app）有效。
  - `adb backup`：仅 `allowBackup=true` 的 app；Android 12 起 targetSdk ≥ 31 的 app 基本不可用，只作旧设备兜底。
  - app 自身导出功能 / 厂商云备份：项目不可控。
- **确需常驻时**：做配套 app，但采用 Shizuku 思路——由 adb 拉起 shell 身份的特权服务，app 通过 binder/socket 调用它，访问范围与 shell 一致。纯 app 形态会丢失 `Android/data` 访问能力。
- **私有数据完整备份**：只有 root 能做到，没有其他办法。
