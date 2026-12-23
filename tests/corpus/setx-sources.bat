@echo off
:: wine-differs: Wine has no setx
setlocal
set K=HKCU\Software\CmdSetx
set E=HKCU\Environment
reg delete %K% /f >nul 2>&1
echo --- from the registry
reg add %K% /v Home /d C:\data /f >nul
reg add %K% /v Num /t REG_DWORD /d 42 /f >nul
reg add %K% /v Ex /t REG_EXPAND_SZ /d ^%%SystemRoot^%%\x /f >nul
reg add %K% /v Mu /t REG_MULTI_SZ /d a\0b /f >nul
reg add %K% /v Qw /t REG_QWORD /d 42 /f >nul
reg add %K% /ve /d dflt /f >nul
for %%n in (Home Num Ex Mu Qw Nope) do (
  setx ZX%%n /k %K%\%%n 2>&1
  call echo el=%%errorlevel%%
)
setx ZXdef /k %K%\ 2>&1
setx X /k HKXX\Software\CmdSetx\Home 2>&1
setx X /k 2>&1
setx /k %K%\Home 2>&1
setx X 1 /k %K%\Home 2>&1
echo --- from a file
echo name value>cfg.txt
echo port 8080>>cfg.txt
echo(>>cfg.txt
echo a,b;c=d	tab  two spaces>>cfg.txt
echo   lead port 99>>cfg.txt
setx /f cfg.txt /x
setx /f cfg.txt /x /d ,;
setx ZXport /f cfg.txt /a 1,1
setx ZXrel /f cfg.txt /r 0,1 "port"
setx ZXback /f cfg.txt /r -1,1 PORT
setx ZXdel /f cfg.txt /a 3,1 /d ,
setx X /f cfg.txt /r 0,1 nosuch 2>&1
echo el=%errorlevel%
setx X /f cfg.txt /a 2,0 2>&1
setx X /f cfg.txt /a x,y 2>&1
setx X /f cfg.txt /a 1 2>&1
setx X /f cfg.txt /a -1,0 2>&1
setx X /f nofile.txt /a 0,0 2>&1
setx X /f cfg.txt 2>&1
setx X /f cfg.txt /x 2>&1
echo el=%errorlevel%
echo --- computers and words
setx ZXloc 1 /s localhost
setx ZXloc 2 /s "%COMPUTERNAME%" /u x /p y 2>&1
setx ZXloc 1 /u x 2>&1
setx A B C 2>&1
setx ZXpct ^%%CMD_NONE^%%x
echo --- what was saved
for %%n in (Home Num Ex Mu def port rel back del loc pct) do (
  for /f "skip=2 delims=" %%l in ('reg query %E% /v ZX%%n') do echo %%l
  reg delete %E% /v ZX%%n /f >nul
)
reg delete %K% /f >nul
exit /b 0
