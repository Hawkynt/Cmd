@echo off
rem MS-DOS 6.22's COPY: "n file(s) copied" without a period; wildcard, folder and joined sources
rem listed with their folder as typed, upper case; a missing joined source is passed over.
md sub
echo a>sub\a.txt
echo b>sub\b.txt
md out
echo [wildcard]
copy sub\*.txt out
echo [folder-to-new-file]
copy sub joined.txt
type joined.txt
echo [single]
copy sub\a.txt single.txt
echo [no-destination]
copy sub\a.txt
echo [join-without-destination]
copy a.txt+sub\b.txt
type a.txt
echo [join-missing-part]
copy sub\a.txt+nosuch.txt part.txt
echo [join-all-missing]
copy nosuch1.txt+nosuch2.txt none.txt
echo [missing]
copy nosuch.txt x.txt
copy nosuch*.txt x.txt
echo [onto-itself]
copy single.txt single.txt
echo [path-not-found]
copy single.txt nosuchdir\x.txt
echo [syntax]
copy
copy a b c
echo [type]
type single.txt
type nosuch.txt
type sub
type sub\*.txt
type a.txt b.txt
echo [errorlevel]
find "zz" single.txt >nul
copy nosuch.txt x.txt >nul
if errorlevel 1 echo still 1
