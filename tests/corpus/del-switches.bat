@echo off
:: wine-differs: Wine deletes hidden and system files without /A
md pdel
cd pdel
call :mk
echo --q
del /q *.txt >nul 2>nul
echo el=%errorlevel%
dir /b /a /on
call :mk
echo --ah
del /q /a:h *.txt >nul 2>nul
dir /b /a /on
call :mk
echo --ro
del ro.txt >nul 2>nul
echo el=%errorlevel%
dir /b /a /on
echo --f
del /f ro.txt >nul 2>nul
dir /b /a /on
call :mk
echo --a
del /q /a *.txt >nul 2>nul
dir /b /a /on
call :mk
echo --p-n
echo n| del /p plain.txt >nul 2>nul
dir /b /a /on
echo --p-y
echo y| del /p plain.txt >nul 2>nul
dir /b /a /on
echo --star-n
echo n| del * >nul 2>nul
dir /b /a /on
echo --as
del /q /a:s *.txt >nul 2>nul
dir /b /a /on
echo --a-r
del /q /a:-r-h-s *.* >nul 2>nul
dir /b /a /on
goto :eof
:mk
attrib -r -h -s *.* >nul 2>nul
del /q /a *.* >nul 2>nul >nul 2>nul
echo x>plain.txt
echo x>hidden.txt
attrib +h hidden.txt
echo x>ro.txt
attrib +r ro.txt
echo x>sys.txt
attrib +s sys.txt
goto :eof
