@echo off
echo hi | clip
echo el %errorlevel%
doskey ls=dir /b $*
echo el %errorlevel%
doskey a=echo one $T echo two
doskey /macros
doskey /macros:all
echo el %errorlevel%
mode xyz
echo el %errorlevel%
mode con: rate=32 delay=1
echo el %errorlevel%
