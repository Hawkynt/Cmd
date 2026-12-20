:: wine-differs: Wine renders blocks, operators and redirections differently under ECHO ON
@prompt $G
@echo on
echo a & echo b
echo a && echo b
echo a || echo b
echo a | find "a"
>f1.txt echo x
echo x 2>&1 >nul
echo y>f2.txt 2>nul
if 1==1 (echo a) else (echo b)
if 1==1 (
echo multi
echo line
)
for %%i in (a b) do echo %%i
for %%i in (a) do (
echo body %%i
)
set /a n=1+1
@echo off
echo done
