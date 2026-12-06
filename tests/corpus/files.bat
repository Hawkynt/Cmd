@echo off
:: wine-differs: Wine prints "<tab>1 file(s) copied" and no MOVE summary; cmd.exe prints "        1 file(s) copied." and "        1 file(s) moved."
md files-tmp\sub\deep
if exist files-tmp\sub\deep\nul echo created
cd files-tmp
echo content> a.txt
copy a.txt b.txt
type b.txt
ren b.txt c.log
if exist c.log echo renamed
move c.log sub
if exist sub\c.log echo moved
dir /b
dir /b /a:d
del a.txt
if not exist a.txt echo deleted
cd ..
rd /s /q files-tmp
if not exist files-tmp echo removed
