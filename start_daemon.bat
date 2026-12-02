@echo off
chcp 65001 >nul
cd /d "%~dp0"
set "MAGIC_VIDEO_RES_DIR=%CD%"
if exist "rust\target\release\magic-video.exe" (
  start "" "rust\target\release\magic-video.exe" --daemon
  goto :eof
)
if exist "rust\target\debug\magic-video.exe" (
  start "" "rust\target\debug\magic-video.exe" --daemon
  goto :eof
)
echo [start_daemon] 找不到 Rust 主程序，请先执行：
echo   cargo build --release -p magic-app --manifest-path rust\Cargo.toml
exit /b 1
