@echo off
:: wine-differs: Wine's CLS writes no form feed and BREAK is unknown to it
call :fail
echo x>QZa.txt
echo redirect-echo: %errorlevel%
call :fail
ren QZa.txt QZb.txt
echo ren: %errorlevel%
call :fail
move QZb.txt QZc.txt >nul
echo move: %errorlevel%
call :fail
md QZrd
rd QZrd
echo rd: %errorlevel%
call :fail
dir /b QZc.txt >nul
echo dir-hit: %errorlevel%
call :fail
cls
echo cls: %errorlevel%
call :fail
color
echo color: %errorlevel%
call :fail
break
echo break: %errorlevel%
call :fail
rem
echo rem: %errorlevel%
call :fail
vol >nul
echo vol: %errorlevel%
call :fail
path >nul
echo path: %errorlevel%
call :fail
prompt $G
echo prompt: %errorlevel%
call :fail
set QZv=1
echo set: %errorlevel%
call :fail
endlocal
echo endlocal: %errorlevel%
call :fail
cd >nul
echo cd-show: %errorlevel%
call :fail
chcp >nul
echo chcp: %errorlevel%
call :fail
call echo x >nul
echo call-echo: %errorlevel%
call :fail
mklink QZlink QZc.txt >nul 2>&1
echo mklink: %errorlevel%
call :fail
assoc >nul
echo assoc: %errorlevel%
call :fail
date /t >nul
echo date: %errorlevel%
call :fail
time /t >nul
echo time: %errorlevel%
call :fail
md QZd
echo md-ok: %errorlevel%
md QZd 2>nul
echo md-exists: %errorlevel%
exit /b
:fail
exit /b 1
