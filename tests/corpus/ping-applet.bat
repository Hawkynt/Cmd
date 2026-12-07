@echo off
:: wine-differs: Wine words the reply differently (no leading blank line, the address in brackets, TTL=64)
ping -n 1 127.0.0.1
echo el=%errorlevel%
ping -n 1 127.0.0.1 >nul && echo up
