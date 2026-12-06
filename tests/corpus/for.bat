@echo off
:: wine-differs: Wine's FOR /F passes empty lines to the body; cmd.exe skips them
set fortest=value
for %%i in (a b,c;d) do echo item %%i
for %%i in ("x y" z) do echo [%%i] [%%~i]
for /l %%n in (1,2,7) do echo l%%n
for /l %%n in (3,-1,1) do echo down%%n
for /l %%n in (1,1,0) do echo never
for /f "tokens=1,2* delims=," %%a in ("a,b,c,d") do echo %%a-%%b-%%c
for /f "tokens=2" %%t in ("one two three") do echo second=%%t
for /f "tokens=*" %%t in ("   leading kept? ") do echo [%%t]
for /f "delims=" %%t in ("  all  of it ") do echo [%%t]
for /f "skip=1 eol=#" %%l in (for-data.txt) do echo data:%%l
for /f "usebackq tokens=1,2 delims==" %%k in (`set fortest`) do echo %%k is %%l
for %%a in (1 2) do for %%b in (x y) do echo %%a%%b
for %%f in (for-*.txt) do echo file %%f %%~nf %%~xf
for %%i in (1 2 3) do (
  echo block %%i
  if %%i==2 echo two
)
for %%i in (a) do echo %%i & echo same-line
