@echo off
rem MS-DOS 6.22's DEL: one name, /P the only switch, hidden and read-only files stay, and a whole
rem folder only after "Are you sure (Y/N)?" (the line ends only after Y).
md D
cd D
echo x>A.TXT
echo x>B.TXT
echo x>R.TXT
attrib +r R.TXT
echo x>H.TXT
attrib +h H.TXT
del
del /q A.TXT
del A.TXT B.TXT
del R.TXT
del H.TXT
del NOSUCH.TXT
del NOSUCH\X.TXT
dir /b
echo [del a.txt]
del a.txt
dir /b
echo [folder, no]
md E
echo x>E\ONE.TXT
echo x>E\TWO.TXT
echo n|del E
dir /b E
echo [star, no]
echo n|del E\*.*
dir /b E
echo [folder, yes]
echo y|del E
dir /b E
echo [errorlevel]
find "zz" B.TXT >nul
del NOSUCH.TXT
if errorlevel 1 echo still 1
