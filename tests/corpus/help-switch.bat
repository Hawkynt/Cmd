@echo off
:: wine-differs: Wine treats "echo x /?" as help, localises help and sets other ERRORLEVELs after dir /? and set /?
echo x /?
cmd /c exit 7
dir /? >nul
echo dir=%errorlevel%
cmd /c exit 7
set /? >nul
echo set=%errorlevel%
cmd /c exit 7
xcopy /? >nul
echo xcopy=%errorlevel%
cmd /c exit 7
findstr /? >nul
echo findstr=%errorlevel%
cmd /c exit 7
for /? >nul
echo for=%errorlevel%
cmd /c exit 7
if /? >nul
echo if=%errorlevel%
cmd /c exit 7
help >nul
echo help=%errorlevel%
cmd /c exit 7
help dir >nul
echo helpdir=%errorlevel%
cmd /c exit 7
help nosuch
echo helpnosuch=%errorlevel%
