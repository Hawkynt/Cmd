@echo off
:: wine-differs: Wine cannot change the code page without a console and reports 0
:: The batch file is stored in CP850; the echoed bytes must come back unchanged under CHCP 850 and 437.
chcp
chcp 850 >nul
chcp
<nul set /p "=„áÄÚÕ" >cp850.txt
fc /b cp850.txt _cp850.bin >nul && echo 850 same
chcp 437 >nul
<nul set /p "=„áÄÚÕ" >cp437.txt
fc /b cp437.txt _cp850.bin >nul && echo 437 same
chcp 65001 >nul
chcp
chcp 1234
echo %errorlevel%
chcp
