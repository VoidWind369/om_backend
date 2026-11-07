@echo off
chcp 65001 >nul
cd /d "%~dp0"
title OM Services Launcher

echo ============================================
echo  OM backend (port 8005) + QQ bot launcher
echo ============================================
echo.
echo Running instances (these will be stopped before restart):
tasklist | findstr /i "om_backend.exe om_qqbot.exe"
echo.
echo Press any key to stop them and open TWO live log windows.
echo Close this window now if you do NOT want to restart.
pause >nul

taskkill /F /IM om_backend.exe >nul 2>&1
taskkill /F /IM om_qqbot.exe >nul 2>&1
timeout /t 1 /nobreak >nul

start "om_backend LOG 8005" cmd /k "chcp 65001 >nul && .\target\release\om_backend.exe"
echo [1/2] backend window opened, waiting for port 8005...
timeout /t 3 /nobreak >nul
start "om_qqbot LOG" cmd /k "chcp 65001 >nul && .\target\release\om_qqbot.exe"
echo [2/2] bot window opened.
echo.
echo Logs stream live in those two windows. Close a window to stop that service.
echo You can close this launcher window now.
pause >nul
