@echo off
:: wine-differs: Wine says Echo is OFF and treats echo, echo= echo+ differently
echo
echo.
echo(
echo:colon
echo/slash
echo.dot
echo;semi
echo,comma
echo=equals
echo+plus
echo   three leading spaces
echo "quoted & stuff | here"
echo ^<tag^> ^& ^| ^^ ^%%
echo 100%%
echo a^
b
echo multi^
 line^
 caret
echo %%~nx0
echo.off
prompt $G
echo on
echo
echo off
echo(on
echo ^"caret quote & inside"
echo "unclosed ^& here
echo end
