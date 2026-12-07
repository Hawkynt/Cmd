@echo off
for %%a in (a b c) do echo [%%a]
for %%a in (1,2;3=4) do echo [%%a]
for %%a in (TEST.*) do echo file %%a
for %%a in (QZ*.NONE literal) do echo [%%a]
for %%A in (x) do echo [%%A] [%%a]
for %%a in ("q w") do echo [%%a]
for %%a in (a) do for %%b in (b) do echo nested
for /l %%a in (1,1,3) do echo slash-l %%a
echo end
