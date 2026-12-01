#!/usr/bin/env bash
# 在 macOS / Linux 上交叉编译 Windows x64 免安装版，输出 release/MDroids_<版本>_windows_x64.zip。
#
# 原理：cargo-xwin 自动下载 Windows SDK / MSVC CRT 头文件与库，配合 LLVM 的 clang-cl / lld-link
# 链接出 x86_64-pc-windows-msvc 可执行文件；跳过 Tauri 打包（--no-bundle），手工把 exe 与 resources 打成 zip。
# Tauri 官方将交叉编译标注为实验性，产物需在 Windows 上实测。
#
# 首次使用需安装（全局）：
#   brew install llvm                       # clang-cl / lld-link / llvm-lib（Linux 用发行版的 llvm、clang、lld）
#   cargo install --locked cargo-xwin
#   rustup target add x86_64-pc-windows-msvc
# 首次构建 cargo-xwin 会下载约 1GB 的 Windows SDK 到 ~/.cache/cargo-xwin（Linux）或 ~/Library/Caches/cargo-xwin（macOS）。
#
# 运行环境要求（目标机器）：Windows 10/11 x64，已安装 WebView2 Runtime（Win11 与新版 Win10 自带）。
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=x86_64-pc-windows-msvc
VERSION=$(node -p "require('./src-tauri/tauri.conf.json').version")
PRODUCT=$(node -p "require('./src-tauri/tauri.conf.json').productName")
BIN=mdroids # Cargo.toml [package] name
OUT_DIR=release
STAGE="$OUT_DIR/${PRODUCT}_${VERSION}_windows_x64"
ZIP="$STAGE.zip"

# Homebrew 的 llvm 默认不进 PATH（与系统 clang 冲突），这里只在本脚本内追加
for d in /opt/homebrew/opt/llvm/bin /usr/local/opt/llvm/bin; do
  [ -d "$d" ] && export PATH="$d:$PATH"
done
[ -d "$HOME/.cargo/bin" ] && export PATH="$HOME/.cargo/bin:$PATH"

missing=()
command -v cargo-xwin >/dev/null || missing+=("cargo install --locked cargo-xwin")
command -v clang-cl >/dev/null || missing+=("brew install llvm")
rustup target list --installed 2>/dev/null | grep -qx "$TARGET" || missing+=("rustup target add $TARGET")
if [ ${#missing[@]} -gt 0 ]; then
  echo "缺少交叉编译依赖，请先执行："
  printf '  %s\n' "${missing[@]}"
  exit 1
fi

[ -d node_modules ] || npm ci

# agent jar 是可选资源；缺失时 WiFi 加速备份不可用，但不影响构建
[ -f src-tauri/resources/mdroids-agent.jar ] || echo "提示：未找到 mdroids-agent.jar，免安装包将不含 WiFi 加速备份（可先执行 agent/build.sh）"

echo "==> 交叉编译 ${TARGET}（前端会由 beforeBuildCommand 自动构建）"
npm run tauri -- build --runner cargo-xwin --target "$TARGET" --no-bundle

EXE="src-tauri/target/$TARGET/release/$BIN.exe"
[ -f "$EXE" ] || { echo "未找到产物 $EXE"; exit 1; }

echo "==> 组装免安装目录 $STAGE"
rm -rf "$STAGE" "$ZIP"
mkdir -p "$STAGE/resources"
cp "$EXE" "$STAGE/$PRODUCT.exe"
# 非安装模式下 Tauri 的 resource_dir 为 exe 所在目录，tauri.conf.json 中 "resources/*" 对应这里的 resources/
find src-tauri/resources -maxdepth 1 -type f ! -name 'README.md' -exec cp {} "$STAGE/resources/" \;

echo "==> 打包 $ZIP"
(cd "$OUT_DIR" && zip -qr "$(basename "$ZIP")" "$(basename "$STAGE")")
rm -rf "$STAGE"
echo "完成：${ZIP}（$(du -h "$ZIP" | cut -f1)）"
