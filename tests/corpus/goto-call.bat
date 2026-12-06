@echo off
goto start
echo skipped
:start
echo at start
call :sub one "two three" four
echo back with %errorlevel%
call :noargs
call :shifter a b c d
call :recurse 3
call echo call %%expands%% twice
set expands=again
call echo call %%expands%% twice
goto :end
:sub
echo sub %0 [%1] [%~2] [%3] [%*]
exit /b 7
:noargs
echo noargs [%1]
goto :eof
:shifter
echo %1 %2
shift
echo %1 %2
shift /2
echo %1 %2 %3
goto :eof
:recurse
if %1==0 goto :eof
set /a next=%1-1
echo depth %1
call :recurse %next%
goto :eof
:end
echo done
