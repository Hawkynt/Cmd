@echo off
:: wine-differs: Wine returns ERRORLEVEL when the batch file ends; cmd.exe the last command's code
set name=World
echo Hello %name%
set "quoted=a b"ignored
echo [%quoted%]
set spaced=  x  
echo [%spaced%]
echo [%undefined%]
set str=Hello World
echo %str:~0,5%^|%str:~-5%^|%str:~6,-2%^|%str:~2,3%
echo %str:World=There%
echo %str:*o=%
echo %str: =_%
echo %STR%
set str=
if defined str (echo still defined) else echo removed
set amp=a^&b
echo [%amp%] 2>nul
set "amp=a&b"
echo ["%amp%"]
set /a n=5
echo %n%
set x=1 & set y=2
echo [%x%] [%y%]
