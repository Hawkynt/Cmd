@echo off
:: wine-differs: Wine's FOR /F does not skip ; comment lines by default
for %%i in (a "b c" d,e;f=g	h) do echo [%%i]
for %%i in (*.QZnomatch) do echo never
for %%i in (QZ*.nomatch literal) do echo literal [%%i]
for /l %%i in (5,-2,0) do echo l %%i
for /l %%i in (1,1,0) do echo never
for /l %%i in (1 1 3) do echo space %%i
for /l %%i in (3) do echo short %%i
for /f "tokens=2,3* delims=," %%a in ("a,b,c,d,e") do echo [%%a][%%b][%%c]
for /f "tokens=1-3" %%a in ("x y") do echo [%%a][%%b][%%c]
for /f "delims=" %%a in ("  lead") do echo [%%a]
for /f %%a in ("  lead x") do echo [%%a]
for /f "tokens=*" %%a in ("   x y  ") do echo [%%a]
for /f "tokens=1,*" %%a in ("one two three") do echo [%%a][%%b]
for /f "tokens=3,1" %%a in ("1 2 3") do echo order [%%a][%%b]
for /f "delims=: tokens=2" %%a in ("key: value") do echo [%%a]
(
echo first
echo ;comment
echo.
echo   spaced
echo #hash
echo last
)>data.txt
for /f %%a in (data.txt) do echo default [%%a]
for /f "eol=# delims=" %%a in (data.txt) do echo eol [%%a]
for /f "skip=2 delims=" %%a in (data.txt) do echo skip [%%a]
for /f "usebackq delims=" %%a in (`echo from command`) do echo [%%a]
copy data.txt "with space.txt" >nul
for /f "usebackq tokens=1" %%a in ("with space.txt") do echo usebackq [%%a]
for /f "delims=" %%a in ('type "with space.txt" ^| find "last"') do echo piped [%%a]
for /f "tokens=1,2 delims=x" %%a in ("axbxc") do echo [%%a][%%b]
for %%a in (1 2) do for %%b in (x y) do echo nested %%a%%b
for %%a in (1) do echo case [%%a][%%A]
for %%? in (q) do echo odd [%%?]
for %%~ in (t) do echo tilde [%%~]
md QZdirA QZdirB 2>nul
for /d %%d in (QZdir*) do echo dir %%d
for /f "tokens=*" %%a in ("") do echo never-empty
for /f %%a in ('echo.') do echo never-blank
for %%i in (a b c) do (
  if %%i==b echo found b
)
set "list=one two three"
for %%w in (%list%) do echo word %%w
for /f "tokens=1-26" %%a in ("1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26") do echo %%a %%m %%z
for /f "delims=" %%a in ("a!b") do echo bang [%%a]
