@echo off
:: MODE CON's status block (sizes vary, so only the labels) and its code page, which is CHCP's;
:: FC's header names the first file as spelled on disk and comes before an open error.
:: wine-differs: Wine keeps the case of FC's file names, and its MODE CON block differs
for /f "tokens=1 delims=:" %%a in ('mode con') do echo [%%a]
mode con | find "Code page"
chcp
md sub
echo a>a.txt
echo b>sub\b.txt
fc a.txt sub\b.txt
echo el=%errorlevel%
fc A.TXT Sub\B.txt
echo el=%errorlevel%
fc a.txt sub\none.txt 2>nul
echo el=%errorlevel%
