@echo off
:: wine-differs: Wine's reg and setx print their own texts (reg: Unable to find …) in another layout
reg delete HKCU\Software\CmdCorpus /f >nul 2>&1
setx CMD_CORPUS_TEST hello 2>&1
echo el %errorlevel%
echo [%CMD_CORPUS_TEST%]
reg query HKCU\Environment /v CMD_CORPUS_TEST 2>&1
reg add HKCU\Software\CmdCorpus /v Name /t REG_SZ /d "a value" /f 2>&1
echo el %errorlevel%
reg add HKCU\Software\CmdCorpus /v Num /t REG_DWORD /d 42 /f 2>&1
reg add HKCU\Software\CmdCorpus /ve /d "the default" /f 2>&1
reg add HKCU\Software\CmdCorpus\Child /f 2>&1
reg query HKCU\Software\CmdCorpus 2>&1
reg query HKCU\Software\CmdCorpus /v Num 2>&1
reg query HKCU\Software\CmdCorpus /ve 2>&1
reg query HKCU\Software\CmdCorpus /v Missing 2>&1
echo el %errorlevel%
reg query HKCU\Software\CmdCorpus /s 2>&1
for /f "tokens=2,*" %%a in ('reg query HKCU\Software\CmdCorpus /v Name ^| find "Name"') do echo parsed [%%b]
reg delete HKCU\Software\CmdCorpus /v Name /f 2>&1
echo el %errorlevel%
reg query HKCU\Software\CmdCorpus /v Name 2>&1
echo el %errorlevel%
reg delete HKCU\Software\CmdCorpus /f 2>&1
echo el %errorlevel%
reg query HKCU\Software\CmdCorpus 2>&1
echo el %errorlevel%
reg query HKCU\Software\NoSuchKeyAtAll 2>&1
echo el %errorlevel%
reg delete HKCU\Environment /v CMD_CORPUS_TEST /f >nul
setx 2>&1
echo el %errorlevel%
reg frobnicate 2>&1
echo el %errorlevel%
