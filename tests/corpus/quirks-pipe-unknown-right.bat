@echo off
echo before
echo x| qzunknowncmd 2>nul
echo after %errorlevel%
