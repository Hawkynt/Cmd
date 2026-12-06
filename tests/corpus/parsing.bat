@echo off
rem this is a comment & echo not run
:: label-style comment
echo one & echo two
echo a && echo b
nonexistent_cmd_q 2>nul || echo or-ran
echo caret ^
continued
echo (literal parens)
(
  echo in block
  echo (nested^) ok
)
if 1==1 (
  rem comment inside block
  echo after rem
)
echo "unbalanced & quote
echo done
exit /b 0
