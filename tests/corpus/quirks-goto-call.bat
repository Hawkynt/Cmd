@echo off
:: wine-differs: Wine leaves ERRORLEVEL 0 after CALL to a missing label
call :show a b
call :show "q 1" two
goto lbl2 extra words
echo skipped
:lbl2 junk after the label
echo at lbl2
set v=val
call echo %%v%%
call set "w=%%v%%-copy"
echo %w%
call :nonexistent 2>nul
echo after missing label errorlevel %errorlevel%
call :shifty a b c d
call :code 5
echo code %errorlevel%
call :code 0 & echo chained
(goto :blk) & echo not-run
:blk
echo at blk
for %%i in (1 2 3) do (
  if %%i==2 goto :brk
  echo loop %%i
)
:brk
echo broke out
call echo a^^b
call echo 100%%%%
set "cmdline=echo built"
%cmdline%
call %%cmdline%%
call :dup
goto :end
:dup
echo first dup
exit /b
:dup
echo second dup
exit /b
:show
echo [%0] [%1] [%~1] [%2]
exit /b
:shifty
shift
echo after shift [%1] [%*]
shift /2
echo after shift/2 [%0] [%1] [%2]
goto :eof
:code
exit /b %1
:end
echo end
