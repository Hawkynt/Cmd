@echo off
:: wine-differs: Wine words the copy count differently, lists full source paths and prints the syntax error on stderr
md pc
cd pc
copy ..\_ctrlz.bin a.bin >nul
copy ..\_c.bin c.bin >nul
echo --single
copy a.bin o1.bin
call :size o1.bin
echo --concat
copy a.bin+c.bin o2.bin
call :size o2.bin
echo --concat-b
copy /b a.bin+c.bin o3.bin
call :size o3.bin
echo --a-src
copy /a a.bin o4.bin
call :size o4.bin
echo --a-then-b
copy /a a.bin /b c.bin o5.bin
call :size o5.bin
echo --src-a
copy a.bin /a o6.bin
call :size o6.bin
echo --dst-b
copy /a a.bin o7.bin /b
call :size o7.bin
echo --a-concat
copy /a a.bin+c.bin o8.bin
call :size o8.bin
echo --b-concat-dst-a
copy /b a.bin+c.bin o9.bin /a
call :size o9.bin
echo --concat-wild
copy *.bin all.out
call :size all.out
goto :eof
:size
for %%f in (%1) do echo size %%~zf
goto :eof
