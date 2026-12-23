@echo off
:: wine-differs: Wine prints "file(s)" in lower case, and other texts for its errors
md src\sub src\empty
echo one>src\a.txt
echo two>src\b.tmp
echo three>src\sub\c.txt
echo --- /D
xcopy src dst /d /i
xcopy src dst /d /i
echo el=%errorlevel%
for /l %%i in (1,1,5000) do rem
echo newer>src\a.txt
xcopy src dst /d /s /y /l
xcopy src dst /d /s /y
type dst\a.txt
echo --- /D:date
xcopy src dd /i /d:01-01-2000 /l
xcopy src dd /i /d:1/1/2099 /l
echo el=%errorlevel%
xcopy src dd /i /d:02-30-2000 2>&1
echo el=%errorlevel%
xcopy src dd /i /d:01.01.2000 2>&1
xcopy src dd /i /d: 2>&1
echo --- /U
md du
echo old>du\a.txt
xcopy src du /u /e /y /q
dir /b du
echo --- /A /M
attrib -a src\b.tmp
xcopy src da /i /a
xcopy src da /i /m /y /l
xcopy src da /i /m /y
xcopy src da /i /m /y
echo el=%errorlevel%
xcopy src\a.txt da /a /y
echo --- /EXCLUDE
echo .TMP >no.lst
echo.>>no.lst
echo \sub\>sub.lst
echo *.txt>wild.lst
xcopy src de /i /e /exclude:no.lst+sub.lst
if not exist de\sub echo no de\sub
if exist de\empty echo de\empty
xcopy src de /exclude:no.lst /y
xcopy src de /exclude:wild.lst /y
xcopy src de /exclude:nofile.lst /y 2>&1
echo el=%errorlevel%
echo --- read-only
attrib +r de\a.txt
xcopy src de /y 2>&1
echo el=%errorlevel%
xcopy src de /y /c 2>&1
echo el=%errorlevel%
xcopy src de /y /r
attrib -r de\a.txt
attrib +r src\a.txt
xcopy src dk /i /q
echo x>>dk\a.txt && echo writable
xcopy src dk /q /y /k
(echo x>>dk\a.txt) 2>nul || echo read-only
attrib -r dk\a.txt
attrib -r src\a.txt
echo --- questions
echo.| xcopy src dk /y /w
echo y| xcopy src\a.txt dk /y /p
echo n| xcopy src\a.txt dk /y /p
echo --- errors
xcopy src dst /zz 2>&1
echo el=%errorlevel%
xcopy src dst /q:x 2>&1
xcopy src dst /exclude 2>&1
xcopy src dst /D/Y
xcopy 2>&1
xcopy src dst extra 2>&1
echo el=%errorlevel%
xcopy src\*.zip dst 2>&1
echo el=%errorlevel%
xcopy src src /y 2>&1
echo el=%errorlevel%
xcopy src src\sub\in /e /i 2>&1
echo el=%errorlevel%
xcopy src dt /t /i
echo el=%errorlevel%
if exist dt\sub if not exist dt\empty echo dt\sub only
xcopy src dt /t /e
if exist dt\empty echo dt\empty
xcopy nosuch\*.txt dt 2>&1
echo el=%errorlevel%
xcopy src\empty dt
echo el=%errorlevel%
exit /b 0
