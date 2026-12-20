@echo off
:: wine-differs: Wine runs internal pipe sides in-process and its FIND rejects /V ""
for %%f in (hello) do (echo %%f) | find "hello"
setlocal enabledelayedexpansion
set v=1
(echo !v!) | find "1"
echo !v! | find "1"
endlocal
set x=1 | set y=2
echo [%x%][%y%]
echo alpha | find "alpha"
(echo a & echo b) | find /v ""
(echo a& echo b) | find /v ""
echo a^&b | find "a"
echo a^^^&b | find "a"
echo 100%% | find "100"
call :lbl | find /v ""
echo el=%errorlevel%
for /f "delims=" %%l in ('echo q ^| find "q"') do echo [%%l]
(
echo multi
echo line
) | find /v ""
if 1==1 (echo yes) | find "yes"
set "w=%%path%%"
echo %w% | find /c "%%"
(echo ^<tag^>) | find "tag"
echo ^<tag^> | find "tag"
ver | find /c "["
goto :eof
:lbl
echo in label
