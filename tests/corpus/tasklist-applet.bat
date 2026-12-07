@echo off
:: wine-differs: Wine prints only the table header when no task matches
tasklist /fi "imagename eq nosuch.exe"
echo el=%errorlevel%
tasklist /fo csv /nh /fi "pid eq 999999999"
