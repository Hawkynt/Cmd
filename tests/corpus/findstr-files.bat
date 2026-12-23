@echo off
:: wine-differs: Wine has no findstr, or one without /S, /G and /F
md fs\sub\deep fs\aaa
cd fs
echo apple>m.txt
echo Apple tart>z.txt
(echo xx&echo apple pie)>sub\b.txt
echo apple>sub\c.log
echo apple deep>sub\deep\d.txt
echo apple aaa>aaa\q.txt
(echo pie&echo nothing)>words.lst
(echo m.txt&echo sub\c.log)>list.lst
(echo m.txt&echo nofile.txt&echo sub\c.log)>missing.lst
echo *.txt>wild.lst
type nul>empty.lst
echo --- /S
findstr /s apple *.txt
echo el=%errorlevel%
findstr /s /i /n apple *.txt
findstr /s /m apple *.txt *.log
findstr /s apple B.TXT
findstr /s apple .\sub\*.txt
findstr /s apple *.none 2>&1
echo el=%errorlevel%
echo --- without /S
findstr apple *.txt
findstr apple m.txt
findstr apple M.TXT sub\C.LOG
findstr apple nofile.txt m.txt 2>&1
echo el=%errorlevel%
findstr apple nofile.txt 2>&1
echo el=%errorlevel%
echo --- /G
findstr /g:words.lst sub\b.txt
findstr /g:words.lst m.txt sub\b.txt
findstr /g:/ sub\b.txt <words.lst
findstr /g:words.lst /c:xx sub\b.txt
findstr /g:nofile.lst sub\b.txt 2>&1
echo el=%errorlevel%
findstr /g:empty.lst sub\b.txt 2>&1
findstr /g: m.txt 2>&1
echo el=%errorlevel%
echo --- /F
findstr /f:list.lst apple
findstr /n /f:/ apple <list.lst
findstr /f:list.lst apple z.txt sub\b.txt
findstr /f:missing.lst apple 2>&1
echo el=%errorlevel%
findstr /f:wild.lst apple 2>&1
findstr /f:empty.lst apple
echo el=%errorlevel%
findstr /f:nofile.lst apple 2>&1
echo el=%errorlevel%
echo --- switches
findstr /q apple m.txt 2>&1
findstr /snc:apple *.log
findstr 2>&1
echo el=%errorlevel%
