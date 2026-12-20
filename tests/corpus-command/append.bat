@echo off
rem MS-DOS 6.22's APPEND: programs that open a file look in the data path (TYPE, FIND, SORT, MORE's
rem input); COPY's sources and FC's first file are found, not opened, so only /X:ON reaches them;
rem DIR and DEL never. A folder that does not exist is not retried, /PATH:OFF leaves folders alone.
md DATA
md SUB
echo found>DATA\A.TXT
append DATA
append
echo [type]
type A.TXT
type SUB\A.TXT
type NOSUCH\A.TXT
echo [find]
find "found" A.TXT
find "found" NOSUCH\A.TXT
echo [sort]
sort <A.TXT
echo [more]
more <A.TXT
echo [copy]
copy A.TXT B.TXT
if exist B.TXT echo B made
echo [fc]
fc A.TXT DATA\A.TXT
fc DATA\A.TXT A.TXT
fc SUB\A.TXT DATA\A.TXT
fc DATA\*.TXT DATA\A.TXT
echo [dir]
dir /b A.TXT
dir /b NOSUCH.TXT
echo [del]
del A.TXT
dir /b DATA
echo [x on]
append /x:on
copy A.TXT B.TXT
type B.TXT
fc A.TXT DATA\A.TXT
echo [path off]
append /x:off /path:off
type SUB\A.TXT
type A.TXT
echo [none]
append ;
append
type A.TXT
