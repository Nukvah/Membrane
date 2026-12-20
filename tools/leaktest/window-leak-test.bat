@echo off
rem Double-click to run the 30-minute window memory leak test. Extra arguments go to the script,
rem e.g. window-leak-test.bat -Minutes 120
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0window-leak-test.ps1" %*
pause
