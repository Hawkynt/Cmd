@echo off
:: wine-differs: Wine keeps the caret of a quoted ^! under delayed expansion; cmd.exe removes it
set outer=1
setlocal
set outer=2
set inner=x
echo inside %outer% %inner%
endlocal
echo outside %outer% [%inner%]
setlocal enabledelayedexpansion
set count=0
for %%i in (a b c) do (
  set /a count+=1
  echo %%i !count! %count%
)
set "msg=bang^!"
echo !msg!
endlocal
echo after [%count%]
setlocal
set result=42
endlocal & set result=%result%
echo result %result%
call :scoped
echo leaked [%scoped%]
goto :eof
:scoped
setlocal
set scoped=yes
goto :eof
