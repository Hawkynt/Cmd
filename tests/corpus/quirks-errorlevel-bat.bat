@echo off
call :fail
set x=1
echo after set: %errorlevel%
call :fail
path %path%
echo after path: %errorlevel%
goto :eof
:fail
exit /b 1
