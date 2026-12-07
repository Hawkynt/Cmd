@echo off
:: wine-differs: Wine cannot create symbolic links
echo hi>target.txt
mklink link.txt target.txt
type link.txt
mklink link.txt target.txt 2>nul
echo el=%errorlevel%
ver >nul
mklink /h hard.txt target.txt
type hard.txt
md dir1
echo in>dir1\f.txt
mklink /d dlink dir1
type dlink\f.txt
mklink /j jlink dir1
type jlink\f.txt
mklink >nul 2>&1
echo el=%errorlevel%
ver >nul
mklink /x a b >nul 2>&1
echo el=%errorlevel%
exit /b 0
