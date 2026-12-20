@echo off
rem COMMAND.COM has no numbered handles: the digit is text, the redirection a plain >.
echo 1>one.txt
type one.txt
echo 2>nul
