@echo off
subst r: .
r:
md src
md dst
echo new>src\a.txt
echo new>src\b.txt
echo old>dst\a.txt
md dst\sub
echo old>dst\sub\a.txt
replace src\*.txt dst
call _el
type dst\a.txt
replace src\*.txt dst /a
call _el
replace src\a.txt dst /s
call _el
replace src\none.txt dst
call _el
replace src\*.txt nodir
call _el
replace src\*.txt dst /u
call _el
replace src\*.txt dst /a /s
call _el
replace src\*.txt dst /x
call _el
replace
call _el
