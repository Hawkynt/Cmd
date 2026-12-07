@echo off
:: wine-differs: Wine keeps the case of the second file name; fc.exe upper-cases it
> a.txt echo alpha
>> a.txt echo beta
>> a.txt echo gamma
> b.txt echo alpha
>> b.txt echo BETA
>> b.txt echo gamma
copy a.txt c.txt >nul
fc a.txt c.txt
echo same=%errorlevel%
fc a.txt b.txt
echo differ=%errorlevel%
fc /c a.txt b.txt >nul
echo nocase=%errorlevel%
fc a.txt missing.txt >nul 2>&1
echo missing=%errorlevel%
