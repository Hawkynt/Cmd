@echo off
:: wine-differs: Wine resets ERRORLEVEL after CALL :label
call :fail
md QZp1
echo md: %errorlevel%
call :fail
call :noop
echo call-label: %errorlevel%
call :fail
<nul set /p "=x" >nul
echo set-p: %errorlevel%
call :fail
cd .
echo cd: %errorlevel%
call :fail
for %%a in (1) do rem
echo for: %errorlevel%
call :fail
if 1==1 rem
echo if: %errorlevel%
call :fail
type nul
echo type: %errorlevel%
call :fail
echo x>nul
echo echo: %errorlevel%
call :fail
ver >nul
echo ver: %errorlevel%
call :fail
(call )
echo call-space: %errorlevel%
call :fail
copy nul QZcopy.txt >nul
echo copy: %errorlevel%
call :fail
del QZcopy.txt
echo del: %errorlevel%
call :fail
setlocal
echo setlocal: %errorlevel%
endlocal
call :fail
pushd .
echo pushd: %errorlevel%
popd
echo popd: %errorlevel%
call :fail
shift
echo shift: %errorlevel%
call :fail
goto next
:next
echo goto: %errorlevel%
call :fail
title x
echo title: %errorlevel%
call :fail
verify >nul
echo verify: %errorlevel%
call :fail
dir /b QZnothing* >nul 2>&1
echo dir-miss: %errorlevel%
call :fail
set /a x=1
echo set-a: %errorlevel%
call :fail
set QZ_NONE 2>nul
echo set-miss: %errorlevel%
exit /b
:fail
exit /b 1
:noop
exit /b
