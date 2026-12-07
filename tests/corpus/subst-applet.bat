@echo off
:: wine-differs: Wine has no SUBST
md sub
> sub\inside.txt echo x
subst q: sub
dir /b q:\
subst q: /d
if exist q:\inside.txt (echo still there) else echo gone
