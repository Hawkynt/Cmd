@echo off
:: wine-differs: Wine drops a whole undefined variable with an edit; cmd.exe only its name and colon
set "s=Hello World hello"
echo [%s:hello=bye%]
echo [%s:*o=X%]
echo [%s:*hello=%]
echo [%s:~0,5%] [%s:~-5%] [%s:~6,-6%] [%s:~-5,2%]
echo [%s:~100%] [%s:~0,100%] [%s:~-100%] [%s:~5,0%] [%s:~3,-100%]
echo [%s: =%] [%s:l=%] [%s:o=%%%]
echo [%s:~1,3%%s:~-1%]
echo [%s:~ 2, 3%]
set "t=a=b=c"
echo [%t:b=%]
echo [%t:~2%]
set "e="
echo e=[%e%] sub=[%e:a=b%] slice=[%e:~1%]
echo undefined=[%QZNOTDEFINED%]
echo pct=[100%%] lone=[50%]
echo [%=%]
set "spaced=  x  "
echo [%spaced%] [%spaced: =%]
setlocal enabledelayedexpansion
echo [!s:o=0!] [!s:~-5!] [!s:*W=w!]
set "n=3"
echo [!s:~%n%,4!]
for /l %%i in (0,4,8) do echo [!s:~%%i,4!]
set "r=World"
echo [!s:%r%=Earth!]
endlocal
