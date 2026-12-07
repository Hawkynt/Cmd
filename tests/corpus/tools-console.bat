@echo off
:: wine-differs: Wine's doskey, clip and mode do not exist or print nothing
echo hi | clip
echo el %errorlevel%
doskey ls=dir /b $* 2>&1
echo el %errorlevel%
doskey a=echo one $T echo two 2>&1
doskey /macros 2>&1
doskey /macros:all 2>&1
echo el %errorlevel%
mode xyz 2>&1
echo el %errorlevel%
mode con: rate=32 delay=1 2>&1
echo el %errorlevel%
