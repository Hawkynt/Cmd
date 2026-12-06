@echo off
setlocal EnableExtensions DisableDelayedExpansion
echo alpha |findstr /l /c:"alpha"
exit /b %errorlevel%
