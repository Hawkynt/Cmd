@echo off
:: wine-differs: Wine has no certutil
<nul set /p =abc>h.txt
certutil -hashfile h.txt 2>&1
echo el %errorlevel%
certutil -hashfile h.txt MD5 2>&1
certutil -hashfile h.txt SHA256 2>&1
certutil -hashfile h.txt sha512 2>&1
certutil -encode h.txt h.b64 2>&1
echo el %errorlevel%
type h.b64
certutil -decode h.b64 h2.txt 2>&1
echo el %errorlevel%
type h2.txt
echo.
certutil -encode h.txt h.b64 2>&1
echo el %errorlevel%
certutil -f -encode h.txt h.b64 >nul
echo el %errorlevel%
certutil -hashfile missing.txt 2>&1
echo el %errorlevel%
certutil -hashfile h.txt NOPE 2>&1
echo el %errorlevel%
