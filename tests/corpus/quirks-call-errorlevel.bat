@echo off
>sub-el.bat echo @echo in-sub [%%errorlevel%%]
cmd /c exit 3
call sub-el.bat
echo after [%errorlevel%]
cmd /c exit 4
call :lbl
echo after-label [%errorlevel%]
cmd /c exit 5
call echo called-echo [%%errorlevel%%]
echo after-echo [%errorlevel%]
goto :eof
:lbl
echo in-label [%errorlevel%]
