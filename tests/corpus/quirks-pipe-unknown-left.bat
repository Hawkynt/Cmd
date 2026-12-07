@echo off
echo before
qzunknowncmd 2>nul | sort
echo after %errorlevel%
