@echo off
:: wine-differs: Wine does not continue REM lines with a caret
echo one& echo two
echo redirect-first >out1.txt
>out2.txt echo redirect-before
type out1.txt
type out2.txt
echo 2>out3.txt digit-redirect
type out3.txt
echo a1>out4.txt
type out4.txt
echo a 1>out5.txt
type out5.txt
(echo grouped1
echo grouped2)>out6.txt
type out6.txt
echo paren) closes-nothing
(
echo a
) & echo after-block
rem echo not run & echo also not run
rem ^
echo continued-rem-line
:: comment line
echo %%%%
echo ^^^^
echo "^^"
echo ^&^&
echo x ^
& echo after-caret-amp
set "a=1" & set "b=2"
echo %a%%b%
echo ;;;,,, leading
;;echo semicolons-before-command
   @echo indented-at
@@echo double-at
echo trailing-caret^
echo |set /p=no-newline
echo.
echo multiple   spaces    kept
echo	tab
for %%a in (1) do @echo at-in-for
echo ^(escaped^)
