@echo off
goto longlabel1
echo skipped
:longlabel2
echo matched on eight characters
goto dup
:dup
echo first dup from the top
goto short
:shortx
echo shortx is not short
:short
echo short found
goto LoWeR
:lower
echo case-insensitive
goto nowhere
echo not reached
