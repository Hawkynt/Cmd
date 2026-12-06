@echo off
for %%i in (1 2 3) do (
  if %%i==2 goto out
  echo loop %%i
)
:out
echo out
for /f "delims=" %%a in ('echo hello ^& echo world') do echo [%%a]
for /f "tokens=1,2" %%a in ('echo a b ^| sort') do echo %%b%%a
set "x=1"
if "%x%"=="1" (
  set x=2
  echo inner %x%
)
echo outer %x%
set var=a b c
for %%w in (%var%) do echo w=%%w
call :lbl "quoted arg"
goto :eof
:lbl
echo %~1 and %1
