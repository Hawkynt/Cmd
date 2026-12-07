@echo off
:: wine-min: 11 (Wine 10 returns 0 for "(call)")
call :ret 5
(call )
echo after-call-space %errorlevel%
(call)
echo after-call %errorlevel%
exit /b 0
:ret
exit /b %1
