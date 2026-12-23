@echo off
cd /d "%~dp0"
mode con cols=130 lines=70
chcp 65001 >nul
zmf-engine.exe pair
pause
