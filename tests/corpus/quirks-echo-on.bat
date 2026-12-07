@echo off
:: wine-differs: Wine renders blocks, & and redirections differently under ECHO ON
prompt $G
echo on
echo hello
echo  two  spaces
set x=1
if 1==1 echo yes
(echo block)
echo a & echo b
echo redirect>nul
rem a remark
:label
@echo hidden
for %%a in (1 2) do echo %%a
call :sub arg
@echo off
echo done
goto :eof
:sub
echo in sub %1
