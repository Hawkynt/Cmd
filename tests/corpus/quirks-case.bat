@echo off
:: wine-differs: Wine changes a variable name's case on SET; cmd.exe keeps the first spelling
set QZMyVar=1
echo %qzmyvar% %QZMYVAR%
set qzmyvar=2
set QZM
if a==A (echo eq) else echo ne
if /i a==A echo ieq
if /I "abc" EQU "ABC" echo iequ
if "a" LSS "b" echo a-lss-b
if "B" GTR "a" (echo B-gtr-a) else echo B-not-gtr-a
if /i "B" GTR "a" echo iB-gtr-a
goto :LaBeL
echo skipped
:label
echo label found
for %%a in (x) do echo [%%a] [%%A]
ECHO upper
eChO mixed
Set QZ2=set-mixed
echo %qz2%
echo hi>CaseFile.TXT
if exist casefile.txt echo exists-ci
type CASEFILE.txt
for %%f in (casef*) do echo listed %%f
for %%f in (casefile.txt) do echo literal %%f
dir /b CASEF*.txt
copy /y casefile.txt Other.TXT >nul
dir /b other.txt
del CASEFILE.TXT oTHER.txt
if not exist casefile.txt echo deleted
CALL :lower
goto :eof
:LOWER
echo called lower
