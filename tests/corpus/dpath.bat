@echo off
:: wine-differs: Wine has no DPATH command
dpath a;b
dpath
echo [%dpath%]
dpath ;
echo [%dpath%]
