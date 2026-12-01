@echo off
setlocal EnableExtensions DisableDelayedExpansion
if not "%~1"=="" if /i not "%~1"=="pareto-residency" (
  echo Usage: Play-Crimson-Pareto.cmd pareto-residency 1>&2
  exit /b 2
)
if not defined CRIMSON_GAME_DIR set "CRIMSON_GAME_DIR=%~dp0..\GTA6.Xbox.v1.0.2.1"
if not exist "%CRIMSON_GAME_DIR%\game_scarlett_master.exe" (
  echo Set CRIMSON_GAME_DIR to your own dump folder containing game_scarlett_master.exe. 1>&2
  exit /b 2
)
set "runner=%~dp0crimson-3d-rtx-pareto-residency.exe"
if not exist "%runner%" set "runner=%~dp0target\release\crimson.exe"
if not exist "%runner%" (
  echo Extract the Windows release or run cargo build --release --locked -p crimson. 1>&2
  exit /b 2
)
if not defined CRIMSON_AMBIENT_AIR set "CRIMSON_AMBIENT_AIR=1.5"
if not defined CRIMSON_CACHE_DIR set "CRIMSON_CACHE_DIR=%LOCALAPPDATA%\Crimson\cache-pareto"
if not defined CRIMSON_TEXTURE_NO_WAIT set "CRIMSON_TEXTURE_NO_WAIT=1"
if not defined CRIMSON_RELAY set "CRIMSON_RELAY=2"
if not defined CRIMSON_WIDE_BACK set "CRIMSON_WIDE_BACK=1"
if not defined CRIMSON_CARD_REHASH_RUNS set "CRIMSON_CARD_REHASH_RUNS=1"
if not defined CRIMSON_JOIN_COPIES set "CRIMSON_JOIN_COPIES=1"
if not defined CRIMSON_INDIRECT_WINDOW set "CRIMSON_INDIRECT_WINDOW=1"
if not defined CRIMSON_RELAY_COPY set "CRIMSON_RELAY_COPY=1"
if not defined CRIMSON_CARD_STEPS set "CRIMSON_CARD_STEPS=2"
if not defined CRIMSON_INDIRECT_BATCH set "CRIMSON_INDIRECT_BATCH=2"
if not defined CRIMSON_MAP_THREADS set "CRIMSON_MAP_THREADS=1"
if not defined CRIMSON_CARD_AWAKE set "CRIMSON_CARD_AWAKE=1"
if not defined CRIMSON_SHOW_AFTER set "CRIMSON_SHOW_AFTER=1"
if not defined CRIMSON_AMBIENT set "CRIMSON_AMBIENT=0.8"
if not defined CRIMSON_THIN set "CRIMSON_THIN=1"
if not defined CRIMSON_JOIN_PARTS set "CRIMSON_JOIN_PARTS=8"
if not defined CRIMSON_UPLOAD_AHEAD set "CRIMSON_UPLOAD_AHEAD=1"
if not defined CRIMSON_LEVELS_ON_DEMAND set "CRIMSON_LEVELS_ON_DEMAND=1"
if not defined CRIMSON_CARD_BUFFERS_MIN_KB set "CRIMSON_CARD_BUFFERS_MIN_KB=64"
if not defined CRIMSON_LOG if not defined RUST_LOG set "CRIMSON_LOG=warn"
"%runner%" run "%CRIMSON_GAME_DIR%\game_scarlett_master.exe" --console series-s --execute
exit /b %errorlevel%
