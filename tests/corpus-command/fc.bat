@echo off
rem MS-DOS 6.22 FC.EXE: names in upper case, no context before lines only one file has at its
rem end, one more empty line after a report, errors on stdout, ERRORLEVEL 1 only without two names.
echo 1>a.txt
echo 2>>a.txt
echo 3>>a.txt
echo 4>>a.txt
echo 5>>a.txt
echo 6>>a.txt
copy a.txt base.txt >nul
echo [eof-deletion]
echo 1>b.txt
echo 2>>b.txt
echo 3>>b.txt
echo 4>>b.txt
fc a.txt b.txt
echo [mid-deletion]
echo 1>c.txt
echo 2>>c.txt
echo 5>>c.txt
echo 6>>c.txt
fc a.txt c.txt
echo [mid-insertion]
echo 1>d.txt
echo 2>>d.txt
echo 3>>d.txt
echo X>>d.txt
echo Y>>d.txt
echo 4>>d.txt
echo 5>>d.txt
echo 6>>d.txt
fc a.txt d.txt
echo [first-line]
echo Z>e.txt
echo 2>>e.txt
echo 3>>e.txt
echo 4>>e.txt
echo 5>>e.txt
echo 6>>e.txt
fc a.txt e.txt
echo [last-line]
echo 1>f.txt
echo 2>>f.txt
echo 3>>f.txt
echo 4>>f.txt
echo 5>>f.txt
echo Z>>f.txt
fc a.txt f.txt
echo [two-changes]
echo 1>g.txt
echo Q>>g.txt
echo 3>>g.txt
echo 4>>g.txt
echo R>>g.txt
echo 6>>g.txt
fc a.txt g.txt
echo [empty]
type nul>h.txt
fc a.txt h.txt
fc h.txt a.txt
echo [switches]
fc /c a.txt g.txt
fc /n a.txt g.txt
echo [binary]
echo ab>x1.txt
echo aB>x2.txt
fc /b x1.txt x2.txt
echo [folder]
md sub
echo x>sub\x.txt
fc sub\x.txt a.txt
echo [errorlevels]
find "1" a.txt >nul
fc a.txt g.txt >nul
if errorlevel 1 echo differ: errorlevel 1
fc a.txt none.txt
if errorlevel 1 echo missing: errorlevel 1
fc a.txt
if errorlevel 1 echo one name: errorlevel 1
if errorlevel 2 echo one name: errorlevel 2
