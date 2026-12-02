@echo off
setlocal
pushd "%~dp0"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0test-distribution.ps1" %*
set "check_exit=%errorlevel%"
if "%check_exit%"=="0" (echo Automated checks passed. See the report in results.) else (echo Checks failed. Keep the console message and any report/log files.)
pause
popd
exit /b %check_exit%
