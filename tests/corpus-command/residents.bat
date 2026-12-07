@echo off
echo --share
share
call _el
share
call _el
echo --nlsfunc
nlsfunc
call _el
nlsfunc
call _el
echo --keyb
keyb
call _el
keyb xx
call _el
keyb gr,,c:\dos\keyboard.sys
call _el
keyb
echo --append
append
call _el
append c:\dos;c:\t
append
append ;
append
echo --smartdrv
smartdrv
call _el
echo --mscdex
mscdex
call _el
mscdex /d:mscd001
call _el
echo --set
set nosuch
call _el
