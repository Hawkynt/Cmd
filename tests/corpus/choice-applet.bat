@echo off
:: wine-differs: Wine writes a BEL into the output for a refused key; Windows' choice.exe beeps at the console
echo n| choice /c yn
echo el=%errorlevel%
echo b| choice /c abc /m "Pick one"
echo el=%errorlevel%
echo x| choice /n /c xy
echo el=%errorlevel%
choice /c yn /t 0 /d n < nul
echo el=%errorlevel%
choice /c yn < nul
echo el=%errorlevel%
echo qz| choice /c xyz
echo el=%errorlevel%
exit /b 0
