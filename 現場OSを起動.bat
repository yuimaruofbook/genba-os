@echo off
rem Double-click to start GenbaOS (builds automatically if Rust/Node.js are installed).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\start.ps1" %*
