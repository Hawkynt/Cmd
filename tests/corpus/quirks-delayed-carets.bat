@echo off
:: wine-differs: Wine keeps carets through delayed expansion
md pd
cd pd
setlocal enabledelayedexpansion
set x=1
echo 1:^^^^ !x!
echo 2:^^!x^^!
echo 3:^^
echo 4:"^^" !x!
echo 5:^^ "!x!"
echo 6:^^^^ "^^" ^^!
echo a>^^!x!.txt
echo b>^^^^z.txt
dir /b
for %%a in (^^^^ !x!) do echo 7:[%%a]
set "y=^^!x!"
echo 8:!y!
