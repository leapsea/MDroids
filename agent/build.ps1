# Windows 构建 mdroids-agent.jar
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$d8 = Get-ChildItem "$sdk\build-tools" | Sort-Object { [version]($_.Name -replace '-.*','') } | Select-Object -Last 1
$plat = Get-ChildItem "$sdk\platforms" -Filter "android-*" | Sort-Object Name | Select-Object -Last 1
Remove-Item -Recurse -Force build -ErrorAction SilentlyContinue
New-Item -ItemType Directory build\classes | Out-Null
$src = Get-ChildItem -Recurse src -Filter *.java | ForEach-Object { $_.FullName }
javac --release 8 -d build\classes $src
$classes = Get-ChildItem -Recurse build\classes -Filter *.class | ForEach-Object { $_.FullName }
& "$($d8.FullName)\d8.bat" --min-api 21 --lib "$($plat.FullName)\android.jar" --output build\agent.zip $classes
Copy-Item build\agent.zip ..\src-tauri\resources\mdroids-agent.jar -Force
Write-Host "已生成 src-tauri\resources\mdroids-agent.jar"
