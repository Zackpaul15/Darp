@echo off
setlocal
title Darp - Fix NVIDIA Shader Heap (Run as Administrator)
set "LARP_ROOT=%~dp0"
if "%LARP_ROOT:~-1%"=="\" set "LARP_ROOT=%LARP_ROOT:~0,-1%"
if not exist "%LARP_ROOT%\bin" set "LARP_ROOT=%LARP_ROOT%\.."

net session >nul 2>&1
if errorlevel 1 (
    echo ====================================================================
    echo  ERROR: Please right-click this file and choose:
    echo         "Run as administrator"
    echo ====================================================================
    echo.
    pause
    exit /b 1
)

echo ====================================================================
echo  Darp: Set NVIDIA Driver Shader Heap (prevents 0x887A0005)
echo ====================================================================
echo.
echo  Choose your GPU VRAM size:
echo    [1] 2048 MiB - 12 GB+ VRAM (RTX 3060 12GB, 4070/4080/4090, 5070/5080/5090)
echo    [2] 1024 MiB -  8-10 GB VRAM (RTX 3070, 3080 10GB, 4060/4060 Ti 8GB)
echo.
choice /c 12 /n /m "Press 1 or 2: "
if errorlevel 2 (
    set "HEAP_MB=1024"
) else (
    set "HEAP_MB=2048"
)

set "DARP_RUNTIME=%LARP_ROOT%\bin\darp-core.exe"
if not exist "%DARP_RUNTIME%" set "DARP_RUNTIME=%LARP_ROOT%\bin\larp.exe"
echo.
echo Applying NVIDIA profile (%HEAP_MB% MiB) to "%DARP_RUNTIME%"...
"%DARP_RUNTIME%" nv-profile --mb %HEAP_MB%
echo.
echo Verifying current status:
"%DARP_RUNTIME%" nv-profile
echo.
echo Done! Now launch Darp.exe normally (NOT as administrator).
echo.
pause