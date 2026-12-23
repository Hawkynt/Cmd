@echo off
:: wine-differs: Wine's robocopy has its own log
setlocal
md src\sub src\empty
<nul set /p "=abc">src\a.txt
<nul set /p "=defgh">src\b.log
<nul set /p "=0123456789">src\sub\c.txt
echo --- first copy
call :show src dst /e /np
echo --- nothing to do
call :show src dst /e /np
echo --- a mirror with extras
md dst\old
<nul set /p "=extra">dst\extra.txt
<nul set /p "=older">dst\old\o.txt
call :show src dst /mir /np
if not exist dst\extra.txt if not exist dst\old echo the extras are gone
echo --- list only
call :show src new /s /l
if not exist new echo nothing was made
echo --- no header, no summary
call :show src d3 /e /np /njh /njs
call :show src d3 /e /np /njh /njs /v
call :show src d3 /e /np /njh /njs /is
echo --- columns
call :show src d4 /e /np /njh /njs /ns
call :show src d5 /e /np /njh /njs /nc
call :show src d6 /e /np /njh /njs /fp
call :show src d7 /e /np /njh /njs /ndl
call :show src d8 /e /np /njs /njh /nfl
robocopy src d9 /njh /njs | find /c "100%%"
robocopy src d9 /njh /njs /is /np | find /c "100%%"
echo --- units
md big
<nul set /p "=0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789">big\f
for /l %%i in (1,1,14) do (
  copy /b big\f+big\f big\g >nul
  move /y big\g big\f >nul
)
call :show big b1 /np /njh
call :show big b2 /np /njh /bytes
echo --- log files
call :show src d10 /np /njh /njs /log:job.log
type job.log | find "New File"
call :show src d10 /np /njh /njs /v /log+:job.log /tee
type job.log | find /c "a.txt"
echo --- errors
call :show nosuch d11
call :show src
call :show src d11 /bogus
exit /b 0

:show
echo ^>^> %*
robocopy %* >show.txt 2>&1
set "code=%errorlevel%"
setlocal enabledelayedexpansion
for /f "usebackq delims=" %%l in ("show.txt") do (
  set "line=%%l"
  set "line=!line:%CD%=T!"
  for %%m in (Started Ended Times) do if not "!line:%%m :=!"=="!line!" set "line=%%m ..."
  if not "!line: ERROR =!"=="!line!" set "line=ERROR !line:* ERROR =!"
  if "!line:Speed :=!"=="!line!" echo(!line!
)
endlocal
echo el=%code%
goto :eof
