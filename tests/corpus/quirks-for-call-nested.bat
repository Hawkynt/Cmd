@echo off
:: wine-differs: Wine substitutes the caller's FOR variables all through a called batch file, never in a called label
for %%a in (one two) do call :sub
for %%a in (C:\dir\file.txt) do call :mods
for %%a in (outer) do call :lvl1
for %%a in (aa) do for %%b in (bb) do call :two
goto :eof
:sub
echo plain [%%a]
for %%x in (.) do echo in-for [%%a]
for %%a in (inner) do echo shadow [%%a]
goto :eof
:mods
for %%x in (.) do echo mods [%%~nxa] [%%~xa]
goto :eof
:lvl1
call :lvl2
goto :eof
:lvl2
for %%x in (.) do echo nested [%%a]
goto :eof
:two
for %%x in (.) do echo two [%%a] [%%b] [%%x]
goto :eof
