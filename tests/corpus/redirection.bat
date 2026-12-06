@echo off
echo first> redir-out.txt
echo second>> redir-out.txt
type redir-out.txt
echo to-stderr 1>&2 2>nul
echo hidden >nul
nonexistent_command_xyz 2>nul
echo errorlevel %errorlevel%
(echo block one
echo block two) > redir-block.txt
type redir-block.txt
echo apple> redir-sort.txt
echo cherry>> redir-sort.txt
echo banana>> redir-sort.txt
sort < redir-sort.txt
echo needle | find "needle"
echo haystack | find "needle" >nul
echo find errorlevel %errorlevel%
set /p line=< redir-out.txt
echo read [%line%]
del redir-out.txt redir-block.txt redir-sort.txt
exit /b 0
