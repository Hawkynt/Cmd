@echo off
:: wine-differs: Wine returns ERRORLEVEL when the batch file ends; cmd.exe the last command's code
if 1==1 echo eq
if not 1==2 echo neq
if "a b"=="a b" echo quoted-eq
if /i ABC==abc echo ci
if ABC==abc (echo bad) else echo case-sensitive
if 5 LSS 10 echo numeric-lss
if "5" LSS "10" (echo bad) else echo string-compare
if 10 GTR 9 echo gtr
if 0x10 EQU 16 echo hex-equ
if abc NEQ abd echo str-neq
if 3 GEQ 3 if 3 LEQ 3 echo nested
set v=1
if defined v echo defined
if not defined nope echo not-defined
if exist if.bat echo exists
if not exist nope.txt echo missing
if exist *.bat echo wildcard
cmd_that_does_not_exist 2>nul
if errorlevel 9009 echo errorlevel-9009
if errorlevel 1 echo errorlevel-ge-1
if not errorlevel 10000 echo below-10000
if 1==2 (echo a) & echo b
if 1==1 (echo then) else echo else & echo tail
if 1==2 (echo then) else echo else & echo tail
if 1==1 (
  echo multi
  echo line
) else (
  echo never
)
