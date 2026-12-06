@echo off
call :ret 5
echo %errorlevel%
call :ret 0 && echo success
call :ret 3 || echo failure
call :ret 2
if errorlevel 2 if not errorlevel 3 echo exactly two
call :ret 5
(call )
echo after-call-space %errorlevel%
(call)
echo after-call %errorlevel%
call :ret 5
ver >nul
echo after-ver %errorlevel%
call :ret 5
set unrelated=1
echo after-set %errorlevel%
call :ret 5
call echo called
echo after-called-command %errorlevel%
exit /b 4
:ret
exit /b %1
