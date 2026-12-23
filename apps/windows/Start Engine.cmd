@echo off
cd /d "%~dp0"
title ZMF Hosting Engine
echo Keep this window open while your servers are running. Press Ctrl+C to stop them safely.
zmf-engine.exe run
pause
