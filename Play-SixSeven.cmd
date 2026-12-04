@echo off
setlocal EnableExtensions DisableDelayedExpansion
if not "%~1"=="" if /i not "%~1"=="pareto-residency" (
  echo Usage: Play-SixSeven.cmd pareto-residency 1>&2
  exit /b 2
)
if not defined SIXSEVEN_GAME_DIR set "SIXSEVEN_GAME_DIR=%~dp0..\game"
if not exist "%SIXSEVEN_GAME_DIR%\game_scarlett_master.exe" (
  echo Set SIXSEVEN_GAME_DIR to your own dump folder containing game_scarlett_master.exe. 1>&2
  exit /b 2
)
set "runner=%~dp0sixseven.exe"
if not exist "%runner%" set "runner=%~dp0target\release\sixseven.exe"
if not exist "%runner%" (
  echo Extract the Windows release or run cargo build --release --locked -p sixseven. 1>&2
  exit /b 2
)
if not defined SIXSEVEN_AMBIENT_AIR set "SIXSEVEN_AMBIENT_AIR=1.5"
if not defined SIXSEVEN_CACHE_DIR set "SIXSEVEN_CACHE_DIR=%LOCALAPPDATA%\sixseven\cache-pareto"
if not defined SIXSEVEN_TEXTURE_NO_WAIT set "SIXSEVEN_TEXTURE_NO_WAIT=1"
if not defined SIXSEVEN_RELAY set "SIXSEVEN_RELAY=2"
if not defined SIXSEVEN_WIDE_BACK set "SIXSEVEN_WIDE_BACK=1"
if not defined SIXSEVEN_CARD_REHASH_RUNS set "SIXSEVEN_CARD_REHASH_RUNS=1"
if not defined SIXSEVEN_JOIN_COPIES set "SIXSEVEN_JOIN_COPIES=1"
if not defined SIXSEVEN_INDIRECT_WINDOW set "SIXSEVEN_INDIRECT_WINDOW=1"
if not defined SIXSEVEN_RELAY_COPY set "SIXSEVEN_RELAY_COPY=1"
if not defined SIXSEVEN_CARD_STEPS set "SIXSEVEN_CARD_STEPS=2"
if not defined SIXSEVEN_INDIRECT_BATCH set "SIXSEVEN_INDIRECT_BATCH=2"
if not defined SIXSEVEN_MAP_THREADS set "SIXSEVEN_MAP_THREADS=1"
if not defined SIXSEVEN_CARD_AWAKE set "SIXSEVEN_CARD_AWAKE=1"
if not defined SIXSEVEN_SHOW_AFTER set "SIXSEVEN_SHOW_AFTER=1"
if not defined SIXSEVEN_AMBIENT set "SIXSEVEN_AMBIENT=0.8"
if not defined SIXSEVEN_THIN set "SIXSEVEN_THIN=1"
if not defined SIXSEVEN_JOIN_PARTS set "SIXSEVEN_JOIN_PARTS=8"
if not defined SIXSEVEN_UPLOAD_AHEAD set "SIXSEVEN_UPLOAD_AHEAD=1"
if not defined SIXSEVEN_LEVELS_ON_DEMAND set "SIXSEVEN_LEVELS_ON_DEMAND=1"
if not defined SIXSEVEN_CARD_BUFFERS_MIN_KB set "SIXSEVEN_CARD_BUFFERS_MIN_KB=64"
if not defined SIXSEVEN_LOG if not defined RUST_LOG set "SIXSEVEN_LOG=warn"
"%runner%" run "%SIXSEVEN_GAME_DIR%\game_scarlett_master.exe" --console series-s --execute
exit /b %errorlevel%
