@echo off
rem COMMAND.COM leaves a called or chained batch file's output where its caller's goes: the
rem redirection on that line only creates the file. A chain from a called file returns to the caller.
prompt $g
echo [file]
call _cin.bat > OUT.TXT
echo [type]
type OUT.TXT
echo [echo on]
call _con.bat > OUT2.TXT
type OUT2.TXT
echo [chain]
call _couter.bat
echo [after]
type OUT3.TXT
if exist OUT3.TXT echo OUT3 made
