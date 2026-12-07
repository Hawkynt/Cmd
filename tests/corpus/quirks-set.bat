@echo off
:: wine-differs: Wine leaves ERRORLEVEL 0 after SET /P from NUL and accepts SET =x
set x=a b   
echo [%x%]
set "y=quoted"  ignored
echo [%y%]
set "z=a"b"c
echo [%z%]
set w="kept quotes"
echo [%w%]
set QZ_A=1
set QZ_C=3
set QZ_B=2
set QZ_
set "QZ_A="
set QZ_
set QZ_NOPE 2>nul || call echo missing errorlevel %%errorlevel%%
set QZ_NOPE= 
echo [%QZ_NOPE%]
set QZ_NOPE=
if defined QZ_NOPE (echo defined) else echo undefined
set /p q=<nul
echo q=[%q%] errorlevel %errorlevel%
echo line1>in.txt
echo line2>>in.txt
set /p q=<in.txt
echo q=[%q%]
set /p "q=prompt> " <in.txt
echo.
echo q=[%q%]
set q=keep
set /p q=<nul
echo q stays [%q%]
set "eq=a=b"
echo [%eq%]
set ^&amp=x
set "spc name=v"
echo [%spc name%]
set =x 2>nul || call echo bad name errorlevel %%errorlevel%%
set "^weird=1"
echo [%^weird%]
set QZ_LEN=0123456789
echo [%QZ_LEN:~-3%]
