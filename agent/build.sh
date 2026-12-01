#!/usr/bin/env bash
# 构建 mdroids-agent.jar（dex 格式，供 app_process 加载）。
# 依赖：JDK 8+，Android SDK build-tools（d8）与任一 platforms/android-XX。
set -euo pipefail
cd "$(dirname "$0")"

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [ -z "$SDK" ]; then
  for d in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
    [ -d "$d" ] && SDK="$d" && break
  done
fi
[ -n "$SDK" ] || { echo "未找到 Android SDK，请设置 ANDROID_HOME"; exit 1; }

D8="$(ls -d "$SDK"/build-tools/*/ | sort -V | tail -1)d8"
ANDROID_JAR="$(ls -d "$SDK"/platforms/android-*/ | sort -V | tail -1)android.jar"
[ -x "$D8" ] || { echo "未找到 d8: $D8"; exit 1; }

rm -rf build && mkdir -p build/classes
javac --release 8 -d build/classes $(find src -name '*.java')
"$D8" --min-api 21 --lib "$ANDROID_JAR" --output build/agent.zip $(find build/classes -name '*.class')
mkdir -p ../src-tauri/resources
cp build/agent.zip ../src-tauri/resources/mdroids-agent.jar
echo "已生成 src-tauri/resources/mdroids-agent.jar"
