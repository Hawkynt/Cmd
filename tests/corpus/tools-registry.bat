@echo off
reg delete HKCU\Software\CmdCorpus /f >nul 2>&1
setx CMD_CORPUS_TEST hello
echo el %errorlevel%
echo [%CMD_CORPUS_TEST%]
reg query HKCU\Environment /v CMD_CORPUS_TEST
reg add HKCU\Software\CmdCorpus /v Name /t REG_SZ /d "a value" /f
echo el %errorlevel%
reg add HKCU\Software\CmdCorpus /v Num /t REG_DWORD /d 42 /f
reg add HKCU\Software\CmdCorpus /ve /d "the default" /f
reg add HKCU\Software\CmdCorpus\Child /f
reg query HKCU\Software\CmdCorpus
reg query HKCU\Software\CmdCorpus /v Num
reg query HKCU\Software\CmdCorpus /ve
reg query HKCU\Software\CmdCorpus /v Missing
echo el %errorlevel%
reg query HKCU\Software\CmdCorpus /s
for /f "tokens=2,*" %%a in ('reg query HKCU\Software\CmdCorpus /v Name ^| find "Name"') do echo parsed [%%b]
reg delete HKCU\Software\CmdCorpus /v Name /f
echo el %errorlevel%
reg query HKCU\Software\CmdCorpus /v Name
echo el %errorlevel%
reg delete HKCU\Software\CmdCorpus /f
echo el %errorlevel%
reg query HKCU\Software\CmdCorpus
echo el %errorlevel%
reg query HKCU\Software\NoSuchKeyAtAll
echo el %errorlevel%
reg delete HKCU\Environment /v CMD_CORPUS_TEST /f >nul
setx
echo el %errorlevel%
reg frobnicate
echo el %errorlevel%
