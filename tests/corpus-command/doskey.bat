@echo off
doskey
call _el
doskey ls=dir /b $*
doskey a=echo one $T echo two
doskey /macros
doskey ls=
doskey /macros
doskey /history
call _el
