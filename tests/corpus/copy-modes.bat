@echo off
:: wine-differs: Wine words the copy count differently, lists full source paths and prints the syntax error on stderr
md pc
cd pc
copy ..\_ctrlz.bin a.bin >nul
copy ..\_c.bin c.bin >nul
echo --single
copy a.bin o1.bin
for %%f in (o1.bin) do echo size %%~zf
echo --concat
copy a.bin+c.bin o2.bin
for %%f in (o2.bin) do echo size %%~zf
echo --concat-b
copy /b a.bin+c.bin o3.bin
for %%f in (o3.bin) do echo size %%~zf
echo --a-src
copy /a a.bin o4.bin
for %%f in (o4.bin) do echo size %%~zf
echo --a-then-b
copy /a a.bin /b c.bin o5.bin
for %%f in (o5.bin) do echo size %%~zf
echo --src-a
copy a.bin /a o6.bin
for %%f in (o6.bin) do echo size %%~zf
echo --dst-b
copy /a a.bin o7.bin /b
for %%f in (o7.bin) do echo size %%~zf
echo --a-concat
copy /a a.bin+c.bin o8.bin
for %%f in (o8.bin) do echo size %%~zf
echo --b-concat-dst-a
copy /b a.bin+c.bin o9.bin /a
for %%f in (o9.bin) do echo size %%~zf
echo --concat-wild
copy *.bin all.out
for %%f in (all.out) do echo size %%~zf
