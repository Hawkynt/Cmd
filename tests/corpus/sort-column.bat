@echo off
:: wine-differs: Wine's sort knows no column and no output file
(echo xxb&echo yya&echo z&echo wwc)>s.txt
(echo 1x&echo 2x&echo 0x&echo 1X&echo 3)>eq.txt
(echo dup&echo dup&echo Dup&echo a)>dup.txt
echo --- column
sort /+3 s.txt
echo --- reversed
sort /+3 /r s.txt
echo --- beyond every line
sort /+10 s.txt
echo --- equal keys
sort /+2 eq.txt
sort /+2 /r eq.txt
echo --- input
sort /+3 <s.txt
type s.txt| sort /+3 /r
echo --- output file
sort /+3 s.txt /o s.txt
echo el=%errorlevel%
type s.txt
echo --- case and duplicates
sort /unique dup.txt
sort /c dup.txt
echo --- errors
sort /+0 s.txt 2>&1
echo el=%errorlevel%
sort /+x s.txt 2>&1
sort /z s.txt 2>&1
sort s.txt eq.txt 2>&1
sort nofile.txt 2>&1
echo el=%errorlevel%
sort s.txt /o nodir\x.txt 2>&1
exit /b 0
