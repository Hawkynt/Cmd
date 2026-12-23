@echo off
:: wine-differs: Wine has no certutil
setlocal
<nul set /p "=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gQUJDREVGfn+AgYL/fHw=">in.b64
certutil -decode in.b64 in.bin
<nul set /p "=abc">abc.txt
type nul>empty
echo --- digests
certutil -hashfile abc.txt MD2
certutil -hashfile abc.txt md4
certutil -hashfile empty MD5
echo el=%errorlevel%
echo --- Base64 that is none, and short Base64
echo !!!>bad.b64
certutil -decode bad.b64 o1.bin
echo el=%errorlevel%
certutil -decode empty o2.bin
echo el=%errorlevel%
<nul set /p "=QUJDRA">short.b64
certutil -decode short.b64 o3.bin
type o3.bin
echo(
certutil -encode empty o4.txt
echo el=%errorlevel%
certutil -encode nofile o4.txt
echo el=%errorlevel%
certutil -decode nofile o4.txt
echo el=%errorlevel%
echo --- arguments
call :first -decode
call :first -decode in.b64
call :first -encode a b c
call :first -hashfile
call :first -hashfile a b c
call :first -encodehex in.bin
call :first -decodehex a b c d
call :first -bogus
call :first -encode -bogus in.bin x.txt
certutil bogus
echo el=%errorlevel%
certutil
echo el=%errorlevel%
echo --- hexadecimal
certutil -encodehex in.bin hex.txt
type hex.txt
certutil -encodehex in.bin hex.txt
echo el=%errorlevel%
for %%t in (0 1 2 3 4 5 6 7 8 9 10 11 12 13 0x40000004 0x40000001 0x4000000c 0x8000000c) do (
  echo type %%t
  certutil -f -encodehex in.bin h.txt %%t
  if not %%t==2 type h.txt
  echo(
)
certutil -encodehex in.bin h14.txt 14
echo el=%errorlevel%
certutil -encodehex in.bin hx.txt x
echo el=%errorlevel%
certutil -encodehex in.bin nodir\x.txt
echo el=%errorlevel%
echo --- and back
for %%t in (4 5 8 10 11 12 0x40000004) do (
  certutil -f -encodehex in.bin h.txt %%t >nul
  certutil -f -decodehex h.txt out.bin
  fc /b in.bin out.bin >nul && echo the same
)
certutil -decodehex bad.b64 o5.bin
echo el=%errorlevel%
certutil -decodehex nofile o5.bin
echo el=%errorlevel%
echo --- downloads
certutil -urlcache -split -f bogus n.txt
echo el=%errorlevel%
certutil -urlcache -split -f http://127.0.0.1:9/none.txt n.txt
echo el=%errorlevel%
certutil -urlcache http://127.0.0.1:9/none.txt delete
echo el=%errorlevel%
exit /b 0

:first
echo ^>^> %*
certutil %* >u.txt
echo el=%errorlevel%
findstr /b "Expected CertUtil:" u.txt
goto :eof
