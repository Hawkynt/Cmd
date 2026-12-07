@echo off
:: wine-min: 11 (Wine 10 strips every quote for the path operator and keeps the name of a path ending in a separator)
echo [%~n0] [%~x0] [%~nx0]
if /i "%~dp0"=="%cd%\" (echo dp0 is the current folder) else echo dp0 differs
if /i "%~f0"=="%cd%\%~nx0" echo f0 is the full path
if /i "%~d0"=="%cd:~0,2%" echo d0 is the drive
set "p=%~p0"
echo p0 ends with [%p:~-1%]
call :args "with space.txt" plain "a"b" ""
for %%f in ("C:\dir one\file.name.ext") do echo [%%~df] [%%~pf] [%%~nf] [%%~xf] [%%~nxf] [%%~dpf]
for %%f in ("a\b\") do echo trailing slash: [%%~nf] [%%~nxf]
for %%f in (.bashrc) do echo dotfile: [%%~nf] [%%~xf]
for %%f in ("noext") do echo noext: [%%~nf] [%%~xf]
for %%f in ("x\..\y.txt") do if /i "%%~ff"=="%cd%\y.txt" echo normalized
<nul set /p "=hello">size.txt
for %%f in (size.txt) do echo size [%%~zf] name [%%~nxf]
md sub 2>nul
<nul set /p "=x">sub\found.txt
set "MYP=%cd%\nothere;%cd%\sub"
call :search found.txt
call :search missing.txt
for %%f in ("%cd%") do if /i "%%~ff"=="%cd%" echo folder full path
exit /b

:args
echo 1=[%1] ~1=[%~1] ~n1=[%~n1] ~x1=[%~x1]
echo 2=[%2] ~2=[%~2]
echo 3=[%3] ~3=[%~3]
echo 4=[%4] ~4=[%~4]
echo 5=[%5] *=[%*]
exit /b

:search
if /i "%~$MYP:1"=="%cd%\sub\%~1" (echo %~1 found on MYP) else echo %~1: [%~$MYP:1]
exit /b
