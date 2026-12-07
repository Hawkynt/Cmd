@echo off
:: wine-differs: Wine's robocopy ends with exit code 16 here
md src\sub
echo a>src\a.txt
echo b>src\b.log
echo c>src\sub\c.txt
robocopy src rdst /njh /njs /ndl /nfl >nul
echo el=%errorlevel%
robocopy src rdst /njh /njs /ndl /nfl >nul
echo el=%errorlevel%
robocopy src rdst2 *.txt /s /njh /njs /ndl /nfl >nul
echo el=%errorlevel%
if exist rdst2\sub\c.txt echo sub copied
if not exist rdst2\b.log echo log skipped
echo x>rdst\extra.txt
robocopy src rdst /njh /njs /ndl /nfl >nul
echo el=%errorlevel%
robocopy src rdst /mir /njh /njs /ndl /nfl >nul
echo el=%errorlevel%
if not exist rdst\extra.txt echo extra purged
if exist rdst\sub\c.txt echo mirrored sub
robocopy nosuch rdst3 >nul
echo el=%errorlevel%
exit /b 0
