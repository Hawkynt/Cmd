@echo off
:: wine-differs: Wine orders some /O listings differently
md pdir
cd pdir
echo 12345678>a.log
ping -n 2 127.0.0.1 >nul
echo 123456789012345678>c.txt
ping -n 2 127.0.0.1 >nul
echo 1234567890123456789012345678>b.txt
:: Linux stamps files with a coarse clock: keep zdir clearly younger than b.txt.
ping -n 2 127.0.0.1 >nul
md zdir
echo --on & dir /b /on
echo --o-n & dir /b /o-n
echo --os & dir /b /os
echo --o-s & dir /b /o-s
echo --oe & dir /b /oe
echo --od & dir /b /od
echo --o-d & dir /b /o-d
echo --ogn & dir /b /ogn
echo --o & dir /b /o
echo --o:n & dir /b /o:n
echo --og-n & dir /b /og-n
echo --dircmd
set DIRCMD=/o-n
dir /b
dir /b /on
set DIRCMD=
echo --ad
dir /b /ad
echo --ah
echo h>hid.txt
attrib +h hid.txt
dir /b
dir /b /ah
dir /b /a
