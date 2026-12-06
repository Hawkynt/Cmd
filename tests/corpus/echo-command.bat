@echo off
:: wine-differs: Wine prints "Echo is OFF" where cmd.exe prints "ECHO is off."
rem ECHO and its many spellings
echo Hello, World!
echo.
echo:colon
echo(paren
echo/slash
echo  two leading spaces
echo trailing space 
echo
echo off
echo ECHO ^& carets ^| ^> ^< ^^
echo "quotes & stay"
echo 100%%
