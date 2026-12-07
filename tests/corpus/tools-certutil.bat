@echo off
<nul set /p =abc>h.txt
certutil -hashfile h.txt
echo el %errorlevel%
certutil -hashfile h.txt MD5
certutil -hashfile h.txt SHA256
certutil -hashfile h.txt sha512
certutil -encode h.txt h.b64
echo el %errorlevel%
type h.b64
certutil -decode h.b64 h2.txt
echo el %errorlevel%
type h2.txt
echo.
certutil -encode h.txt h.b64
echo el %errorlevel%
certutil -f -encode h.txt h.b64 >nul
echo el %errorlevel%
certutil -hashfile missing.txt
echo el %errorlevel%
certutil -hashfile h.txt NOPE
echo el %errorlevel%
