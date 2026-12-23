@echo off
:: wine-differs: Wine's reg has other texts, no COMPARE and no COPY
setlocal
set K=HKCU\Software\CmdRegOps
reg delete %K% /f >nul 2>&1
echo --- questions
reg add %K% /v x /d 1 /f
(echo n)|reg add %K% /v x /d 2
reg query %K% /v x
(echo y)|reg add %K% /v x /d 3
(echo n)|reg delete %K% /v x
echo el=%errorlevel%
(echo Yes)|reg delete %K% /v x
echo el=%errorlevel%
(echo n)|reg delete %K%
echo el=%errorlevel%
(echo y)|reg delete %K% /va
echo --- EXPORT
reg add %K% /ve /d "a \ q" /f >nul
reg add %K% /v dw /t REG_DWORD /d 42 /f >nul
reg add %K% /v bin /t REG_BINARY /d 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435 /f >nul
reg add %K% /v mu /t REG_MULTI_SZ /d one\0two /f >nul
reg add %K% /v no /t REG_NONE /f >nul
reg add %K%\Zsub\deep /v d /d 1 /f >nul
reg add %K%\Asub /f >nul
reg export %K% t.reg
type t.reg
(echo n)|reg export %K% t.reg
reg export %K% t.reg /y
reg export %K%\none u.reg 2>&1
reg export %K% nodir\t.reg 2>&1
reg export %K% 2>&1
echo --- IMPORT
reg delete %K% /f >nul
reg import t.reg 2>&1
(
  echo REGEDIT4
  echo.
  echo [HKEY_CURRENT_USER\Software\CmdRegOps]
  echo "bin"=-
  echo "new"="v"
  echo "ex"=hex^(2^):25,50,25,00
  echo.
  echo [-HKEY_CURRENT_USER\Software\CmdRegOps\Zsub]
)>i.reg
reg import i.reg 2>&1
reg query %K% /s
echo garbage>bad.reg
reg import bad.reg 2>&1
reg import nofile.reg 2>&1
echo el=%errorlevel%
echo --- COPY
reg copy %K% %K%2 /s
reg copy %K% %K%2 /f
reg copy %K% %K% /f 2>&1
reg copy %K%\none %K%2 /f 2>&1
echo --- COMPARE
reg compare %K% %K%2 /s
echo el=%errorlevel%
reg add %K% /v onlya /d 5 /f >nul
reg add %K%2 /v dw /d 42 /f >nul
reg add %K%2\subb /f >nul
reg compare %K% %K%2 /s
echo el=%errorlevel%
reg compare %K% %K%2 /oa /s
reg compare %K% %K%2 /os
reg compare %K% %K%2 /on
reg compare %K% %K%2 /v new
echo el=%errorlevel%
reg compare %K% %K%2 /v onlya 2>&1
reg compare %K% %K% 2>&1
reg compare %K% %K%2 /oa /od 2>&1
echo el=%errorlevel%
echo --- hive files
reg save %K%\none t.hiv 2>&1
reg save %K% 2>&1
reg load %K% t.hiv 2>&1
reg unload HKCU\x 2>&1
reg flags HKCU\x query 2>&1
reg delete %K% /f >nul
reg delete %K%2 /f >nul
exit /b 0
