@echo off
if a==a echo eq
if a==A (echo eq-ci) else echo ne
if a==A echo ci
if not a==A echo case-sensitive
if "%1"=="" echo no-args
if exist TEST.BAT echo exists
if exist QZNONE.TXT echo never
if not exist QZNONE.TXT echo missing
if exist NUL echo nul
choice /c:yn /t:y,1 > nul
if errorlevel 1 echo el1
if errorlevel 2 echo el2
if not errorlevel 2 echo not-el2
if /i a==A echo slash-i
if 1 lss 2 echo lss
echo end
