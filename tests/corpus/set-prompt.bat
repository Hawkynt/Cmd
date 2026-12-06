@echo off
:: wine-min: 11 (Wine 10's SET /P reads the whole redirected file)
echo first> setp.txt
echo second>> setp.txt
set /p line=< setp.txt
echo read [%line%]
set /p "answer=question? " < setp.txt
echo.
echo answer [%answer%]
del setp.txt
