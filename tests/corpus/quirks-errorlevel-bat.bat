@echo off
:: wine-min: 11 (Wine 10 returns ERRORLEVEL when the batch file ends)
call :fail
set x=1
echo after set: %errorlevel%
call :fail
path %path%
echo after path: %errorlevel%
goto :eof
:fail
exit /b 1
