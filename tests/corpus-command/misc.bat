@echo off
echo 1
if /i a==A echo slash-i
echo 2
if 1 lss 2 echo lss
echo 3
if a==a (echo paren) else echo else-part
echo 4
(echo grouped)
echo 5
echo a & echo b
echo 6
echo a && echo b
echo 7
echo a | find "a"
echo 8
set lower=1
set Mixed=2
set | find "LOWER"
set | find "MIXED"
echo 9
if "a b"=="a b" echo quoted-space
echo 10
if exist . echo dot
if exist ..\NUL echo dirnul
echo 11
echo %%~nx0 [%~nx0]
echo 12
set x=a
if %x%==a echo unquoted
if %undefined%==a echo boom
echo 13
