@echo off
:: wine-differs: Wine sets ERRORLEVEL 1 on SET /A errors (cmd.exe the message id) and assigns on overflow
set /a a=010
echo octal=%a%
set /a a=0x1F
echo hex=%a%
set /a a=-0x10
echo neghex=%a%
set /a a=2147483647+1
echo wrap=%a%
set /a a=-2147483647-2
echo wrapneg=%a%
set /a a=0x7FFFFFFF*2
echo mulwrap=%a%
set /a a=-7%%3, b=7%%-3, c=-7/2, d=7/-2
echo mod=%a% %b% div=%c% %d%
set /a "a=5&3, b=5|3, c=5^3"
echo bits=%a% %b% %c%
set /a "a=1<<31, b=-16>>2, c=1<<32"
echo shift=%a% %b% %c%
set /a "a=~5, b=!5, c=!0, d=-(-3)"
echo unary=%a% %b% %c% %d%
set /a a=(1+2)*3-4/2
echo prec=%a%
set /a "a=3, a*=4, a-=2, a/=3, a%%=3"
echo compound=%a%
set /a "a=1, a<<=4, a|=1, a^=3, a&=6, a>>=1"
echo compound2=%a%
set /a a=x=y=5
echo chain=%a% %x% %y%
set /a "a=undef1*3+undef2"
echo undefined=%a%
set n=7
set /a a=n*n, b=%n%*2
echo byname=%a% %b%
set "expr=2+3"
set /a a=expr*2
echo exprvar=%a%
set /a a= 1 + 2 * 3 
echo spaces=%a%
set /a a=1,2
echo comma=%a%
set /a a=08 2>nul
echo bad-octal errorlevel=%errorlevel% a=%a%
set /a a=99999999999 2>nul
echo too-big errorlevel=%errorlevel% a=%a%
set /a a=5/0 2>nul
echo div0 errorlevel=%errorlevel% a=%a%
set /a a=1+ 2>nul
echo missing-operand errorlevel=%errorlevel% a=%a%
set /a a=(1 2>nul
echo unbalanced errorlevel=%errorlevel% a=%a%
set /a "a=0x80000000"
echo minint=%a%
set /a "a=-2147483648"
echo minlit=%a%
set /a "a=4294967295"
echo uint=%a%
set /a "a=1 ? 2 : 3" 2>nul
echo ternary errorlevel=%errorlevel% a=%a%
set /a "a=3>2" 2>nul
echo compare errorlevel=%errorlevel% a=%a%
set /a v=7
echo silent=%v%
set /a "q=0" & set /a q+=1, q+=1
echo q=%q%
