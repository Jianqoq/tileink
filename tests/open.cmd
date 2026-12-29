@echo off
setlocal
python -B "%~dp0snapshots.py" open %*
if errorlevel 1 (
    pause
    exit /b 1
)
