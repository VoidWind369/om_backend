@echo off
REM Allow inbound TCP 8005 for om_backend (needs administrator)
REM Usage: double-click this file, then click "Yes" on the UAC prompt.

net session >nul 2>&1
if not "%errorLevel%"=="0" (
  echo Requesting administrator privileges...
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)

echo Adding firewall rule for TCP 8005 ...
netsh advfirewall firewall delete rule name="om_backend 8005" >nul 2>&1
netsh advfirewall firewall add rule name="om_backend 8005" dir=in action=allow protocol=TCP localport=8005 profile=any
echo.
echo Done. Local addresses:
ipconfig | findstr /C:"IPv4"
echo.
echo Open http://^<that-ip^>:8005/ on your phone (same WiFi).
pause
