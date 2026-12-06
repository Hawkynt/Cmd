@echo off
setlocal EnableExtensions DisableDelayedExpansion
echo alpha|findstr /l /c:"beta"
exit /b %errorlevel%
