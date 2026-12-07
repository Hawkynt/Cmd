@echo off
:: wine-differs: Wine returns ERRORLEVEL when the batch file ends; cmd.exe the last command's code
set /a a=7*(3+1)
echo %a%
set /a b=a/3, c=a%%3
echo %b% %c%
set /a d=0x10 + 010
echo %d%
set /a "e=1<<4 | 1"
echo %e%
set /a f=-7/2
echo %f%
set /a g=2147483647+1
echo %g%
set /a h=a+=2
echo %a% %h%
set /a "i=!0, j=~0"
echo %i% %j%
set v=  42
set /a k=v*2
echo %k%
set /a "l=undefinedvar+1"
echo %l%
set /a m=1/0 2>nul
echo m=[%m%] errorlevel nonzero
