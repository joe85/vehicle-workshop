@echo off
setlocal
pushd "%~dp0"
set "model=%~1"
if not defined model set "model=viper_gta5"
powershell.exe -NoProfile -File "%~dp0launch.ps1" -Direct -PhotoModel "%model%" -Both
set "result=%errorlevel%"
if not "%result%"=="0" pause
popd
exit /b %result%
