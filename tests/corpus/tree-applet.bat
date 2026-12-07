@echo off
:: wine-differs: Wine has no TREE
md top\one\deep
md top\two
> top\one\file.txt echo x
for /f "skip=3 delims=" %%l in ('tree /a /f top') do echo(%%l
