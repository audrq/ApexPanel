@echo off
cd /d "%TEMP%" & powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0kaldir.ps1" & pause & exit
