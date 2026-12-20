@echo off
rem MS-DOS 6.22's DIR, the parts without dates: names in upper case (/L lower), /O, the /W columns
rem (padded to 12, a [folder] to 14, a TAB between, five to a line), counts that include folders.
rem Listings go to a file outside the folder: MS-DOS pipes leave their temporary files in it.
md P
cd P
type nul>A.TXT
type nul>B.TXT
type nul>D
md E
type nul>E\C.TXT
type nul>F.TXT
type nul>H.TXT
attrib +h H.TXT
echo [b]
dir /b
echo [l]
dir /b /l
echo [o-n]
dir /b /o-n
echo [ogn]
dir /b /ogn
echo [ah]
dir /b /ah
echo [a]
dir /b /a
echo [w]
dir /w >..\W.TXT
find "TXT" <..\W.TXT
echo [counts]
dir >..\O1.TXT
find "file(s)" <..\O1.TXT
dir /a >..\O2.TXT
find "file(s)" <..\O2.TXT
dir A.TXT >..\O3.TXT
find "file(s)" <..\O3.TXT
echo [s]
dir /s >..\S.TXT
find "file(s)" <..\S.TXT
find "Total" <..\S.TXT
echo [dircmd]
set DIRCMD=/o-n
dir /b
set DIRCMD=
