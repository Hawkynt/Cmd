@echo off
:: wine-differs: Wine lacks IF CMDEXTVERSION
if 10 GTR 9 echo numeric
if "10" GTR "9" (echo quoted-numeric) else echo quoted-string
if 010 EQU 8 echo octal-equ
if 0x10 EQU 16 echo hex-equ
if 08 EQU 8 (echo 08-numeric) else echo 08-string
if -1 LSS 0 echo negative
if +5 EQU 5 echo plus
if 1 == 1 echo spaced
if 1==1 echo tight
if "a b"=="a b" echo quoted-space
if ab==ab echo bare
if not defined QZNOPE echo not-defined
if defined PATH echo path-defined
call :code 3
if errorlevel 0 echo el-ge-0
if errorlevel 2 echo el-ge-2
if errorlevel 4 (echo el-ge-4) else echo el-lt-4
if %errorlevel%==3 echo el-eq-3
if not errorlevel 3 (echo not-ge-3) else echo ge-3
if errorlevel 3 if not errorlevel 4 echo exactly-3
call :code -1
if errorlevel 0 (echo neg-ge-0) else echo neg-lt-0
call :code 0
if exist . echo dot-exists
if exist nul echo nul-exists
if exist QZnothing.txt (echo yes) else echo no-file
if exist "QZ dir\" echo never
md "QZ dir"
if exist "QZ dir\" echo dir-with-backslash
if cmdextversion 2 echo extversion-2
if [%~1]==[] echo no-args
set "e="
if "%e%"=="" echo empty
if /i "%e%" neq "x" echo neq
if "abc" LEQ "abd" echo leq
if 2 GEQ 2 echo geq
if a EQU A (echo equ-cs) else echo equ-case-sensitive
if 1 equ 1.0 (echo float-equal) else echo float-string
if "1"=="1" if "2"=="2" (echo nested-yes) else echo nested-no
if 1==2 (echo one) else if 2==2 (echo else-if) else echo three
if 1==1 (
  echo block
) else (
  echo never
)
if 1==1 echo same-line & echo also-same
if 1==2 echo not & echo skipped-too
exit /b 0
:code
exit /b %1
