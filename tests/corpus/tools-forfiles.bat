@echo off
md ff\sub
<nul set /p =abc>ff\a.txt
<nul set /p =hello>ff\b.log
<nul set /p =x>ff\sub\c.txt
forfiles /p ff /m *.txt /c "cmd /c echo @file @fname @ext @isdir @fsize"
echo el %errorlevel%
forfiles /p ff /s /m *.txt /c "cmd /c echo @relpath"
forfiles /p ff /c "cmd /c if @isdir==TRUE echo dir @file"
forfiles /p ff /m a.txt /c "cmd /c echo 0x41 0x22quoted0x22 @FILE"
forfiles /p ff /m a.txt
forfiles /p ff /m *.none /c "cmd /c echo x"
echo el %errorlevel%
forfiles /p nonexist /c "cmd /c echo x"
echo el %errorlevel%
forfiles /p ff /m *.txt /d +01/01/2100 /c "cmd /c echo future"
echo el %errorlevel%
forfiles /p ff /m *.txt /d -0 /c "cmd /c echo past @file"
echo el %errorlevel%
forfiles /p ff /m a.txt /c "cmd /c exit 3"
echo el %errorlevel%
forfiles /x
echo el %errorlevel%
