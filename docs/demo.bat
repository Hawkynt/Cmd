@echo off
setlocal enabledelayedexpansion
echo Running %~nx0 on %OS%, in !CD:~0,2!
set /a total=0
for /l %%i in (1,1,4) do (
  set /a total+=%%i*%%i
  echo   %%i squared, running total !total!
)
for /f "tokens=1,2 delims=:" %%a in ("answer:42") do echo The %%a is %%b.
ver
