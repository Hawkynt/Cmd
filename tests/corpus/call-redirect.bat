@echo off
rem A redirected CALL redirects what the called batch file or label prints (issue #46).
prompt $g
echo [file]
call _call-in.bat > out.txt
echo [console]
type out.txt
type inner.txt
echo [stderr]
call _call-in.bat > out.txt 2>&1
type out.txt
echo [label]
call :sub > out.txt
type out.txt
echo [echo on]
call _call-on.bat > out.txt
type out.txt
echo [stdin]
echo fed> in.txt
call _call-read.bat < in.txt
goto :eof
:sub
echo sub
