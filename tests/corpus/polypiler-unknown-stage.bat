@echo off
:: wine-differs: Wine exits 255; cmd.exe exits 9009, which a Unix exit status truncates to 49
setlocal EnableExtensions DisableDelayedExpansion
echo alpha|polypiler-test-unregistered
exit /b %errorlevel%
