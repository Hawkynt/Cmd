@echo off
md src
md dst\sub
echo new>src\a.txt
echo new>src\b.txt
echo old>dst\a.txt
echo old>dst\sub\a.txt
subst R: .
pushd R:\
replace src\*.txt dst
echo el %errorlevel%
type dst\a.txt
replace src\*.txt dst /a
echo el %errorlevel%
dir /b dst
replace src\a.txt dst /s
echo el %errorlevel%
replace src\none.txt dst
echo el %errorlevel%
replace src\*.txt nodir
echo el %errorlevel%
replace src\*.txt dst /a /s
echo el %errorlevel%
replace src\*.txt dst /x
echo el %errorlevel%
replace
echo el %errorlevel%
popd
subst R: /d
