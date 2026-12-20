@echo off
rem COMMAND.COM has no dynamic variables: they are undefined, so empty in a batch file.
echo [%errorlevel%] [%cd%] [%random%] [%date%] [%time%] [%cmdcmdline%]
