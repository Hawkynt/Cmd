@echo off
:: wine-differs: Wine prints "file(s)" in lower case, and "would be copied" for /L
md src\sub
echo a>src\a.txt
echo b>src\b.log
echo c>src\sub\c.txt
xcopy src dst /i
echo el=%errorlevel%
xcopy src dst2 /s /i /q
echo el=%errorlevel%
xcopy src\*.txt dst3\ /y
echo el=%errorlevel%
xcopy nosuch dst4\ /i 2>&1
echo el=%errorlevel%
xcopy src dst5 /e /i /l
echo el=%errorlevel%
if exist dst5 (echo dst5 exists) else echo no dst5
xcopy src\a.txt dst /y
echo el=%errorlevel%
type dst2\sub\c.txt
