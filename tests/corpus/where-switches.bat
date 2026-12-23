@echo off
:: wine-differs: Wine's where knows no switches
setlocal
md t\sub\deep t\aaa
type nul>t\a.txt
type nul>t\z.txt
type nul>t\run.bat
type nul>t\noext
type nul>t\aaa\a.txt
type nul>t\sub\a.txt
type nul>t\sub\b.txt
type nul>t\sub\run.cmd
type nul>t\sub\deep\a.txt
set "T=%CD%\t"
echo --- /R
call :show /r t *.txt
call :show /r t\ a.txt b.txt
call :show /r t run
call :show /r t noext
call :show /r t a.txt *.none
call :show /r t *.none
call :show /r nodir *.txt
call :show /r t\a.txt *.txt
echo --- /Q /F
where /q /r t *.txt
echo el=%errorlevel%
where /q /r t *.none
echo el=%errorlevel%
call :show /f /r t b.txt
echo --- places
set "D=%T%;%T%\sub"
call :show $D:run
call :show $NOPE:run
call :show "%T%\sub:*.txt"
call :show "%T%\a.txt"
echo --- errors
call :show /r
call :show /r t
call :show /r t $D:run
call :show /z t
call :show /f /f t
exit /b 0

:show
where %* >found.txt 2>&1
set "code=%errorlevel%"
setlocal enabledelayedexpansion
for /f "usebackq delims=" %%l in ("found.txt") do (
  set "line=%%l"
  echo !line:%T%=T!
)
endlocal
echo el=%code%
goto :eof
