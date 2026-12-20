@echo off
:: wine-differs: Wine keeps carets through delayed expansion
md pd2
cd pd2
setlocal enabledelayedexpansion
set x=1
set f=out.txt
echo 1:"^^ !x!" ^^
echo hi >!f!
type out.txt
echo 2:^^^^
echo 3:!x! ^^^^ "^^" ^^^^!x!
echo 4:^^^^ ^^!x!
echo 5:^^!x! ^^^^
if "^^!x!"=="^1" (echo 6:if-a) else (echo 6:if-b)
if ^^^^==^^ (echo 7:if-c) else (echo 7:if-d)
for %%a in (^^^^ ^^!x!) do echo 8:[%%a]
for /f "delims=" %%a in ("^^ !x!") do echo 9:[%%a]
set "y=a^^b"
echo 10:!y! ^^
set z=!x!^^^^
echo 11:[!z!]
call echo 12:^^^^ !x!
