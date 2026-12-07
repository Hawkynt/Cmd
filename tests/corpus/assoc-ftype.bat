@echo off
:: wine-differs: Wine has no default associations and words a missing one differently
assoc .bat
assoc .zzq 2>nul
echo el=%errorlevel%
ver >nul
assoc .zzq=zzqfile
echo el=%errorlevel%
assoc .zzq
assoc .zzq=
assoc .zzq 2>nul
ver >nul
ftype batfile
ftype nosuchtype 2>nul
echo el=%errorlevel%
ftype zzqfile=notepad "%%1"
ftype zzqfile
ftype zzqfile=
ftype zzqfile 2>nul
echo el=%errorlevel%
assoc | find /i ".cmd="
exit /b 0
