@echo off
:: wine-differs: Wine has no replace
md src
md dst\sub
echo new>src\a.txt
echo new>src\b.txt
echo old>dst\a.txt
echo old>dst\sub\a.txt
subst R: .
pushd R:\
replace src\*.txt dst 2>&1
echo el %errorlevel%
type dst\a.txt
replace src\*.txt dst /a 2>&1
echo el %errorlevel%
dir /b dst
replace src\a.txt dst /s 2>&1
echo el %errorlevel%
replace src\none.txt dst 2>&1
echo el %errorlevel%
replace src\*.txt nodir 2>&1
echo el %errorlevel%
replace src\*.txt dst /a /s 2>&1
echo el %errorlevel%
replace src\*.txt dst /x 2>&1
echo el %errorlevel%
replace 2>&1
echo el %errorlevel%
popd
subst R: /d
