:: wine-differs: Wine renders blocks, operators and redirections differently under ECHO ON
@prompt $G
@echo on
(
echo one
echo two
echo three
)
(
echo a & echo b
echo c
)
if 1==1 (
echo x
) else (
echo y
echo z
)
echo p >nul 2>&1
echo q 2>nul
(echo r) >nul
echo s>nul & echo t
echo u && (
echo v
)
for %%i in (1) do (
echo w%%i
echo w2
)
@echo off
