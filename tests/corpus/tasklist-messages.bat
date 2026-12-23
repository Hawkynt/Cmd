@echo off
:: TASKLIST: what does not depend on the running processes
:: wine-differs: Wine's tasklist has neither these filters nor these messages
echo -- /bogus
tasklist /bogus 2>&1
echo %errorlevel%
echo -- bogus
tasklist bogus 2>&1
echo %errorlevel%
echo -- /fi
tasklist /fi 2>&1
echo %errorlevel%
echo -- /fo
tasklist /fo 2>&1
echo %errorlevel%
echo -- /fo xml
tasklist /fo xml 2>&1
echo %errorlevel%
echo -- /fo list /nh
tasklist /fo list /nh 2>&1
echo %errorlevel%
echo -- /nh /nh
tasklist /nh /nh 2>&1
echo %errorlevel%
echo -- /m /v
tasklist /m /v 2>&1
echo %errorlevel%
echo -- /svc /v
tasklist /svc /v 2>&1
echo %errorlevel%
echo -- /fi "imagename"
tasklist /fi "imagename" 2>&1
echo %errorlevel%
echo -- /fi "imagename gt cmd"
tasklist /fi "imagename gt cmd" 2>&1
echo %errorlevel%
echo -- /fi "bogus eq 1"
tasklist /fi "bogus eq 1" 2>&1
echo %errorlevel%
echo -- /fi "pid eq x"
tasklist /fi "pid eq x" 2>&1
echo %errorlevel%
echo -- /fi "cputime gt 10"
tasklist /fi "cputime gt 10" 2>&1
echo %errorlevel%
echo -- /fi "cputime gt 00:99:00"
tasklist /fi "cputime gt 00:99:00" 2>&1
echo %errorlevel%
echo -- /fi "status eq bogus"
tasklist /fi "status eq bogus" 2>&1
echo %errorlevel%
echo -- /fi "status gt running"
tasklist /fi "status gt running" 2>&1
echo %errorlevel%
echo -- /fi "memusage gt 999999999"
tasklist /fi "memusage gt 999999999" 2>&1
echo %errorlevel%
echo -- /fi "imagename eq nosuch.exe" /fo csv
tasklist /fi "imagename eq nosuch.exe" /fo csv 2>&1
echo %errorlevel%
echo -- /fi "windowtitle eq N/A"
tasklist /fi "windowtitle eq N/A" 2>&1
echo %errorlevel%
echo -- /m nosuch.dll
tasklist /m nosuch.dll 2>&1
echo %errorlevel%
echo -- /svc /fi "imagename eq nosuch.exe"
tasklist /svc /fi "imagename eq nosuch.exe" 2>&1
echo %errorlevel%
echo -- /v /fo list /fi "username eq nosuch"
tasklist /v /fo list /fi "username eq nosuch" 2>&1
echo %errorlevel%
echo -- /fi "session eq x"
tasklist /fi "session eq x" 2>&1
echo %errorlevel%
echo -- /fi "modules eq nope.dll"
tasklist /fi "modules eq nope.dll" 2>&1
echo %errorlevel%
echo -- /fi "services eq nosuch"
tasklist /fi "services eq nosuch" 2>&1
echo %errorlevel%
echo -- /fi "sessionname eq nosuch"
tasklist /fi "sessionname eq nosuch" 2>&1
echo %errorlevel%
exit /b 0
