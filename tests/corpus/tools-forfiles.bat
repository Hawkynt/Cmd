@echo off
:: wine-differs: Wine has no forfiles
md ff\sub
<nul set /p =abc>ff\a.txt
<nul set /p =hello>ff\b.log
<nul set /p =x>ff\sub\c.txt
forfiles /p ff /m *.txt /c "cmd /c echo @file @fname @ext @isdir @fsize" 2>&1
echo el %errorlevel%
forfiles /p ff /s /m *.txt /c "cmd /c echo @relpath" 2>&1
forfiles /p ff /c "cmd /c if @isdir==TRUE echo dir @file" 2>&1
forfiles /p ff /m a.txt /c "cmd /c echo 0x41 0x22quoted0x22 @FILE" 2>&1
forfiles /p ff /m a.txt 2>&1
forfiles /p ff /m *.none /c "cmd /c echo x" 2>&1
echo el %errorlevel%
forfiles /p nonexist /c "cmd /c echo x" 2>&1
echo el %errorlevel%
forfiles /p ff /m *.txt /d +01/01/2100 /c "cmd /c echo future" 2>&1
echo el %errorlevel%
forfiles /p ff /m *.txt /d -0 /c "cmd /c echo past @file" 2>&1
echo el %errorlevel%
forfiles /p ff /m a.txt /c "cmd /c exit 3" 2>&1
echo el %errorlevel%
forfiles /x 2>&1
echo el %errorlevel%
