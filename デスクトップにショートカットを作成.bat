@echo off
rem Creates a desktop shortcut that starts GenbaOS.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\start.ps1" -Shortcut
