@echo off
set foo=bar
echo [%foo%] [%FOO%]
set | find "FOO="
set x = 1
echo [%x%] [%x %]
set QZ=
echo [%QZ%] [%undefined%]
echo pct=[100%%] lone=[50%]
echo args [%0] [%1] [%2] [%9]
call :sub 2>nul
echo after
set foo=
set | find "FOO"
echo [%~1]
echo [%foo:a=b%]
