@echo off
rem MS-DOS 6.22's MORE starts with an empty line and reads standard input only.
echo a>one.txt
echo b>>one.txt
echo [redirected]
more <one.txt
echo [piped]
type one.txt|more
echo [argument]
find "a" one.txt >nul
more one.txt
if errorlevel 1 echo errorlevel 1
if errorlevel 2 echo errorlevel 2
