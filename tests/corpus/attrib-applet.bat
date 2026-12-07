@echo off
:: wine-differs: Wine's attrib keeps neither the hidden nor the cleared archive bit here
> plain.txt echo x
attrib -a plain.txt
attrib +h +r plain.txt
for /f "delims=" %%l in ('attrib plain.txt') do set "line=%%l"
echo [%line:~0,8%]
attrib -h -r +a plain.txt
for /f "delims=" %%l in ('attrib plain.txt') do set "line=%%l"
echo [%line:~0,8%]
