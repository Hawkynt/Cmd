@echo off
:: wine-differs: Wine substitutes the caller's FOR variables all through a called batch file, never in a called label
for %%a in (one) do call _helper-for.bat
for %%a in (two) do call _helper-for.bat x
for %%a in (three) do call :lbl
for %%a in (four) do (
call :lbl
)
goto :eof
:lbl
call _helper-for.bat
echo label-plain [%%a]
goto :eof
