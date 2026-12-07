@echo off
:: wine-differs: Wine honours the quoted dir\nul trick and shifts by 32 and more
qzunknowncmd 2>nul
echo unknown: %errorlevel%
cmd /c qzunknowncmd 2>nul
echo child-unknown: %errorlevel%
cmd /c exit 200
echo child-200: %errorlevel%
md QZd2
if exist QZd2\nul (echo unquoted-nul) else echo no-unquoted-nul
if exist "QZd2\nul" (echo quoted-nul) else echo no-quoted-nul
if exist QZd2\ (echo trailing-sep) else echo no-trailing-sep
if exist QZd2\. (echo trailing-dot) else echo no-trailing-dot
if exist nul (echo nul) else echo no-nul
if exist con (echo con) else echo no-con
if exist QZnodir\nul (echo nodir-nul) else echo no-nodir-nul
if "a-b" LSS "ab" (echo hyphen-lss) else echo hyphen-not-lss
if "a-c" LSS "ab" (echo hyphen2-lss) else echo hyphen2-not-lss
if "_" LSS "0" (echo underscore-lss-digit) else echo underscore-not-lss-digit
if "0" LSS "a" (echo digit-lss-letter) else echo digit-not-lss-letter
if "Z" LSS "a" (echo Z-lss-a) else echo Z-not-lss-a
if "a" LSS "A" (echo a-lss-A) else echo a-not-lss-A
if "ab" LSS "B" (echo ab-lss-B) else echo ab-not-lss-B
if "~" LSS "!" (echo tilde-lss-bang) else echo tilde-not-lss-bang
if "[" LSS "a" (echo bracket-lss-a) else echo bracket-not-lss-a
if "a b" LSS "ab" (echo space-lss) else echo space-not-lss
if "10a" LSS "9a" (echo 10a-lss-9a) else echo 10a-not-lss-9a
if /i "a" EQU "A" (echo i-equ) else echo i-not-equ
set /a "a=-16>>32, b=16>>32, c=1<<33, d=1<<-1, e=-1>>1, f=8>>-1"
echo shifts %a% %b% %c% %d% %e% %f%
set /a "a=3>2" 2>nul
echo gt %errorlevel%
set /a "a=3 2" 2>nul
echo two-numbers %errorlevel%
set /a "a=1+@" 2>nul
echo at %errorlevel%
set /a "a=" 2>nul
echo empty %errorlevel%
set /a 2>nul
echo bare %errorlevel%
