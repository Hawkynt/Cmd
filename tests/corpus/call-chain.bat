@echo off
:: wine-differs: Wine returns to the caller after a redirected chain
rem A batch file named without CALL replaces the running one, and from a CALLed file control
rem returns to the caller; on a redirected line the chained file writes to the redirection and
rem all batch processing ends with it (recorded from cmd.exe).
echo [plain chain]
call _call-outer2.bat
echo [after plain]
echo [redirected chain]
call _call-outer.bat
echo [after redirected]
