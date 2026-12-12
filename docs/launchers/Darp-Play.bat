@echo off
rem ============================================================
rem  Darp — Unified Launcher (Auto VRAM Preset, Save Backup, Log Cleanup)
rem  Double-click to play. Never run elevated.
rem ============================================================
setlocal
title Darp
set "LARP_ROOT=%~dp0"
if "%LARP_ROOT:~-1%"=="\" set "LARP_ROOT=%LARP_ROOT:~0,-1%"

if not exist "%LARP_ROOT%\game-dir.txt" (
    if exist "%LARP_ROOT%\1-Select-Game-Folder.bat" (
        call "%LARP_ROOT%\1-Select-Game-Folder.bat"
    )
)
if not exist "%LARP_ROOT%\game-dir.txt" (
    echo ERROR: game-dir.txt not found. Run 1-Select-Game-Folder.bat first.
    pause
    exit /b 1
)

set "LARP_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "LARP_OLD_CP=%%c"
chcp 65001 >nul
set /p "LARP_GAME_DIR="<"%LARP_ROOT%\game-dir.txt"
if defined LARP_OLD_CP chcp %LARP_OLD_CP% >nul
set "LARP_GAME_DIR=%LARP_GAME_DIR:"=%"
if "%LARP_GAME_DIR:~-1%"=="\" set "LARP_GAME_DIR=%LARP_GAME_DIR:~0,-1%"
set "LARP_GAME_EXE=%LARP_GAME_DIR%\game_scarlett_master.exe"

if not exist "%LARP_GAME_EXE%" (
    echo ERROR: game_scarlett_master.exe not found at:
    echo   %LARP_GAME_EXE%
    echo Run 1-Select-Game-Folder.bat to select the correct folder.
    pause
    exit /b 1
)

for %%D in (cache data logs mods) do (
    if not exist "%LARP_ROOT%\%%D" mkdir "%LARP_ROOT%\%%D"
)

set "DARP_PRESET=series-s"
for /f "usebackq delims=" %%P in (`powershell -NoProfile -ExecutionPolicy Bypass -File "%LARP_ROOT%\darp-housekeeping.ps1" -Action DetectPreset -LarpRoot "%LARP_ROOT%"`) do set "DARP_PRESET=%%P"

set "DARP_CONSOLE_ARG=--console %DARP_PRESET%"
echo %* | findstr /i /c:"--console" >nul
if not errorlevel 1 set "DARP_CONSOLE_ARG="

powershell -NoProfile -ExecutionPolicy Bypass -File "%LARP_ROOT%\darp-housekeeping.ps1" -Action PruneLogs -LarpRoot "%LARP_ROOT%"

for /f %%T in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "TS=%%T"
set "RUNLOG=%LARP_ROOT%\logs\play-%TS%.log"

set "LARP_CACHE_DIR=%LARP_ROOT%\cache"
set "LARP_DATA_DIR=%LARP_ROOT%\data"
set "LARP_DLSS_PATH=%LARP_ROOT%\bin\dlss"
set "LARP_FSR_PATH=%LARP_ROOT%\bin\fsr"
set "LARP_SHADER_REPLACE=%LARP_ROOT%\bin\shader-replace"
set "LARP_CONTROLS_INI=%LARP_ROOT%\controls.ini"
set "LARP_NO_MODS=1"
rem An MFG Unlocker DLL in Darp's folder is not loaded unasked. Set LARP_MFG_UNLOCKER
rem yourself, or turn "MFG Unlocker" on in the F10 menu, and that choice is used.
if not defined LARP_MFG_UNLOCKER (
    set "LARP_MFG_UNLOCKER=0"
    findstr /s /r /i /c:"^ *mfg_unlocker *= *1" "%LARP_DATA_DIR%\menu_style.ini" >nul 2>&1 && set "LARP_MFG_UNLOCKER="
)
set "LARP_DISPLAY_MODE=borderless"
set "LARP_PIPELINE_WAIT_MS=8"
set "LARP_LOG=info"

echo.
if defined DARP_CONSOLE_ARG (
    echo   Darp Launcher: preset=%DARP_PRESET%  ^(override with --console series-s or series-x^)
) else (
    echo   Darp Launcher: using custom --console flag from arguments
)
echo   Log: %RUNLOG%
echo.

set "DARP_RUNTIME=%LARP_ROOT%\bin\darp-core.exe"
if not exist "%DARP_RUNTIME%" set "DARP_RUNTIME=%LARP_ROOT%\bin\larp.exe"
pushd "%LARP_ROOT%"
"%DARP_RUNTIME%" run "%LARP_GAME_EXE%" --execute %DARP_CONSOLE_ARG% %* >"%RUNLOG%" 2>&1
set "CODE=%ERRORLEVEL%"
popd

echo.
echo   Darp exited with code %CODE%
if "%CODE%"=="0" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%LARP_ROOT%\darp-housekeeping.ps1" -Action BackupSave -LarpRoot "%LARP_ROOT%"
) else (
    echo   Backup skipped ^(non-zero exit^). Check %RUNLOG% and %LARP_ROOT%\logs\ for details.
)
pause
exit /b %CODE%
