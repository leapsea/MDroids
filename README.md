# MDroids

[English](README_en.md) | 简体中文

基于 Rust + Tauri 2 + Vue 3 的 Android 多设备管理桌面应用：一台电脑统一管理几十至上百台手机，实时缩略图监控、投屏操控、批量执行任务、定时调度、文件备份。

![设备墙](docs/screenshots/devices.png)

## 能做什么

| 模块 | 功能 |
| --- | --- |
| 设备墙 | USB / WiFi 设备自动上线（`track-devices` 推送，不轮询）；定时截图缩略图；在线 / 未授权 / 离线状态；按名称、序列号、备注搜索；设备别名与备注（以硬件序列号为键，USB/WiFi 切换不丢失） |
| 设备分组 | 标签式分组（一台设备可属于多个组），按分组筛选、批量设置分组 |
| 批量操作 | 对选中设备批量执行 shell 命令、启动 / 停止应用、安装 APK、备份、重启、关机 |
| 投屏操控 | 基于 scrcpy-server 的独立操控窗口，H.264 经 WebCodecs 硬解；支持触控、滚动、按键、文本输入、通知栏、旋转、熄屏等 |
| 单设备操作 | 截图保存、开启无线调试（USB 转 WiFi）、重启 / 关机、按设备设置定时任务 |
| 应用管理 | 列出用户 / 系统应用；启动（自动识别桌面入口或指定 Activity）、停止、冻结 / 解冻、导出 APK、卸载；多设备批量安装 APK |
| 文件管理 | 浏览设备文件系统，上传、下载、新建目录、删除；整目录备份到本地 |
| WiFi 加速备份 | 可选推送自研 agent（`app_process` 启动，随机令牌认证，用完即退），大批量备份不经 adb server |
| 定时任务 | cron 表达式（秒级）+ 动作（启动 / 停止应用、shell、安装 APK、重启、关机）+ 目标（全部 / 指定设备 / 分组）；立即执行、执行记录 |
| 设备发现 | mDNS 发现局域网内的无线调试设备，一键连接 / 配对码配对（Android 11+） |
| 工具链 | 内置 platform-tools 下载与版本检查，或切换为本机 adb；scrcpy-server 自动下载；下载地址可远端配置覆盖 |
| 其他 | 日间 / 夜间 / 跟随系统主题；macOS 与 Windows（含免安装 zip） |

## 界面截图

> 截图中的设备、应用、任务均为演示数据。

| 仪表盘 | 应用管理 |
| --- | --- |
| ![仪表盘](docs/screenshots/dashboard.png) | ![应用管理](docs/screenshots/apps.png) |
| **文件管理** | **定时任务** |
| ![文件管理](docs/screenshots/files.png) | ![定时任务](docs/screenshots/tasks.png) |

## 技术栈

| 层 | 选型 | 说明 |
| --- | --- | --- |
| 桌面框架 | Tauri 2 | 自定义协议 `thumb://` 传缩略图，Channel 传二进制视频流 |
| 后端 | Rust 2021 + tokio | 直接实现 adb smart-socket / sync 协议，不派生 adb 子进程 |
| 存储 | SQLite（rusqlite bundled） | 设备备注、分组、定时任务与执行记录 |
| 调度 / 发现 | cron、mdns-sd | 秒级 cron 调度；无线调试设备发现 |
| 网络 / 图片 | reqwest + rustls、image、zip | 工具链下载解压；截图缩放为 JPEG |
| 前端 | Vue 3（Composition API）+ Pinia + Vue Router + TypeScript | 事件驱动的被动状态同步 |
| 样式 | Tailwind CSS v4 | 日 / 夜主题调色板 |
| 构建 | Vite 6、vue-tsc | |
| 投屏 | scrcpy-server v5 + WebCodecs | 免 ffmpeg 依赖 |
| 备份 agent | Java（仅依赖 `java.*`，d8 转 dex） | 见 [AGENT_PERMISSIONS.md](docs/AGENT_PERMISSIONS.md) |

分层与数据流见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

## 环境要求

| 依赖 | 说明 |
| --- | --- |
| Rust ≥ 1.77 | `rustup` 安装 |
| Node.js ≥ 18 | 前端构建 |
| Tauri 2 系统依赖 | macOS: Xcode Command Line Tools；Windows: WebView2 + MSVC |
| （可选）Android SDK build-tools | 仅构建 WiFi 备份 agent 时需要 `d8` |

投屏解码依赖 WebCodecs：macOS 13+（WKWebView）、Windows 10/11 WebView2 均支持。

## 运行

```bash
npm install
npm run tauri dev        # 开发
npm run tauri build      # 打包
```

首次启动后在「仪表盘」下载内置 platform-tools，或改用本机环境（PATH / ANDROID_HOME 中的 adb）。

## 发布版本（GitHub Actions）

推送版本 tag 后，[release.yml](.github/workflows/release.yml) 会自动打包并生成 **Release 草稿**，检查安装包后在 GitHub 上手动公开：

```bash
git tag v0.2.0
git push origin v0.2.0
```

- 版本号取自 tag，无需修改 `tauri.conf.json` 等文件；`v0.2.0-beta.1` 这类带后缀的 tag 会标记为预发布。
- 产物：macOS（Apple 芯片 / Intel）`.dmg`、Windows x64 安装程序与免安装 zip、`SHA256SUMS.txt`，均包含 WiFi 备份 agent。
- 打包失败可在 Actions 页面重新运行，会替换草稿中的同名文件；已公开的版本不会被覆盖。
- 安装包没有开发者证书签名：macOS 首次打开需在「系统设置 → 隐私与安全性」中允许，Windows 可能出现 SmartScreen 提示。

## 交叉编译 Windows x64 免安装版（macOS / Linux）

```bash
./scripts/build-windows-zip.sh
```

产物为 `release/MDroids_<版本>_windows_x64.zip`（解压即用：`MDroids.exe` + `resources/`）。
首次需安装 `llvm`、`cargo-xwin` 与 `x86_64-pc-windows-msvc` 目标，缺失时脚本会列出安装命令。
目标机器需 Windows 10/11 x64 且已安装 WebView2 Runtime。交叉编译为 Tauri 实验性功能，发布前请在 Windows 上实测。

## 构建 WiFi 备份 agent（可选）

```bash
./agent/build.sh          # macOS / Linux
./agent/build.ps1         # Windows PowerShell
```

生成 `src-tauri/resources/mdroids-agent.jar` 后重新运行/打包应用即可在备份对话框中选择「WiFi 加速」。

## 远端下载地址配置

内置默认值在 `src-tauri/resources/remote-config.json`（编译期嵌入，不在设置页显示）。
无需重新发版即可替换：在应用配置目录放置同名文件即可覆盖：

- macOS：`~/Library/Application Support/com.mdroids.app/remote-config.json`
- Windows：`%APPDATA%\com.mdroids.app\remote-config.json`

可配置 platform-tools 各平台下载地址、版本清单地址、scrcpy-server 版本与下载地址。
注意 scrcpy-server 版本号必须与 `version` 字段一致（协议握手会校验）。

## 数据位置

应用数据目录（macOS `~/Library/Application Support/com.mdroids.app/`）下：

- `mdroids.db`：设备备注、定时任务与执行记录（SQLite）
- `platform-tools/`：内置的 platform-tools（开发构建下载到项目根目录的 `platform-tools/`）
- `scrcpy/`：scrcpy-server

设计说明见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。
