# 架构设计

## 0. 摘要

- 后端 Rust 直接实现 adb server 的 smart-socket 协议与 sync 协议（tokio 异步），**不派生 adb 子进程**；官方 adb server 只负责 USB/TCP 多路复用与授权。
- 设备列表靠 `host:track-devices-l` 推送驱动，不轮询；截图按并发上限轮询并缩成 JPEG，经自定义协议 `thumb://` 取图，IPC 只传时间戳。
- 投屏：推送 scrcpy-server，经 adb 直连设备 `localabstract` socket（无 forward 端口管理），H.264 原样经 Tauri Channel 二进制推给前端，WebCodecs 硬解。
- 备份：默认 adb sync；可选推送自研 agent（app_process）走 WiFi 直连，大批量备份不经过 adb server。agent 的权限范围与「为什么不做成 app」见 [AGENT_PERMISSIONS.md](AGENT_PERMISSIONS.md)。
- 关键取舍：列表不做 100 路实时视频（WebView 解码能力上限），实时画面只在「操控」窗口。

## 1. 需求与约束

| 项 | 取值 |
| --- | --- |
| 设备规模 | 50–200 台（假定） |
| 截图刷新 | 默认 10s / 并发 6，可配置 |
| 投屏延迟 | 局域网 < 150ms（假定），仅操控窗口 |
| 平台 | macOS、Windows（Linux 可编译，未作为目标） |
| 安全 | agent 监听随机令牌认证；空闲 10 分钟或 adb 连接断开即退出 |

核心实体：Device（adb serial + 硬件序列号 uid）、KnownDevice（备注持久化，以 uid 为键，USB/WiFi 切换不丢备注）、Task（cron + 动作 + 目标 uid）、ScrcpySession、BackupJob。

## 2. 分层

```
Vue 视图 ──invoke/event/channel──▶ commands（参数转换）
                                     │
                                     ▼
                                 services（业务）──▶ domain trait（仓储接口）◀── storage（SQLite 实现）
                                     │
                                     ▼
                                 adb（协议客户端） / toolchain（下载、探测）
```

- `state.rs` 是组合根，所有依赖在此注入；服务只依赖 `DeviceRepository` / `TaskRepository` trait（DIP）。
- 选型：tokio（异步 IO）、rusqlite（单文件、零运维）、reqwest+rustls（下载）、mdns-sd（发现）、cron（调度）、image（缩略图）、WebCodecs（解码，免 ffmpeg 依赖）。

## 3. 目录

```
src-tauri/src
├── adb/          协议层：protocol(帧) client(host/transport 服务) sync(文件) server(生命周期)
├── config/       Settings(用户可见) + RemoteConfig(下载地址，仅 JSON)
├── domain/       实体与仓储 trait，无外部依赖
├── storage/      SQLite 仓储实现
├── toolchain/    platform-tools 探测/下载/解压，scrcpy-server 与 agent jar 定位
├── services/     devices screenshot apps executor scheduler files agent discovery scrcpy
├── commands/     Tauri 命令（薄层）
├── state.rs      依赖装配
└── lib.rs        Builder、自定义协议、命令注册
src/              Vue 3 + Pinia + Tailwind v4
agent/            WiFi 备份 agent（Java，仅依赖 java.*，d8 转 dex）
```

## 4. 数据流示例

- 设备上线：adb server 推送 → `DeviceService.apply` → 读取 getprop 得到 uid → `DeviceRepository.touch_seen` → `devices:changed` 事件 → Pinia store。
- 定时任务：`Scheduler` 每秒检查 (上次, 现在] 是否有触发点 → uid 解析为在线 serial → `Executor.run_batch`（并发 16）→ 写执行记录 → `tasks:run` 事件。
- 操控：`scrcpy_start` → 推送 server → `shell:app_process …` → 连接 localabstract 两次（视频、控制）→ 视频泵写 Channel；前端控制消息 JSON → Rust 按 scrcpy v5 二进制格式序列化写入控制 socket。

## 5. 工程

- 错误：`AppError`（thiserror）统一序列化为字符串返回前端；后台循环记录 tracing 日志后自愈重试（adb server 断开后自动重连）。
- 日志：`RUST_LOG=debug npm run tauri dev`。
- 配置隔离：`settings.json`（用户）与 `remote-config.json`（运维）分离；内置默认值编译期嵌入，配置目录同名文件覆盖。

## 6. 瓶颈与演进

| 瓶颈 | 现状 | 演进 |
| --- | --- | --- |
| 单 adb server | 200 台以内可用 | 多 USB Hub 分组 + 多 server 端口（`ANDROID_ADB_SERVER_PORT`），AdbClient 已按地址实例化 |
| 截图带宽 | screencap PNG 全尺寸传输 | 改为 agent 内 `screencap` 缩放后传 JPEG |
| 列表实时画面 | 不支持 | 可视区域内低码流 scrcpy（max_size 360、5fps）+ 并发上限 |
| 任务补跑 | 不补跑 | 记录计划触发时间，启动时按策略补跑 |
| 应用名称 | 只显示包名 | agent 内调用 PackageManager 读取 label 与图标 |
