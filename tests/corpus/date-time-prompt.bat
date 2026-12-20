@echo off
:: wine-differs: Wine localises the DATE and TIME texts and leaves out the refusals
echo --date
for /f "tokens=1-3" %%a in ('echo.^|date') do echo %%a %%b %%c
echo --time
for /f "tokens=1-3" %%a in ('echo.^|time') do echo %%a %%b %%c
echo --bad-date
date 13-45-2026 <nul
echo el=%errorlevel%
echo --bad-time
time 25:99 <nul
echo el=%errorlevel%
