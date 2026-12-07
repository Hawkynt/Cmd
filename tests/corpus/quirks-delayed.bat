@echo off
:: wine-differs: Wine's phase 5 treats carets differently
setlocal enabledelayedexpansion
set x=1
(set x=2& echo pct=%x% bang=!x!)
echo !x!!
echo ^^!x^^!
echo "^!x^!"
echo caret^^ only
echo caret^^ with !x!
echo 100%% !x!
set "y=a!b"
echo y=[!y!]
set "z=a^!b"
echo z=[!z!]
set sum=0
for %%a in (1 2 3) do (set /a sum+=%%a & echo running !sum!)
echo !undefined!.
echo [!x:~0,1!] [!x:2=two!]
set "name=x"
for %%n in (!name!) do echo for-bang [!%%n!]
setlocal disabledelayedexpansion
echo off: !x!
endlocal
echo on again: !x!
endlocal
echo after endlocal [!x!]
setlocal
set inner=1
endlocal & set outer=%inner%
echo tunnel outer=[%outer%] inner=[%inner%]
