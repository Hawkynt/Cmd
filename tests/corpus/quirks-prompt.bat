@echo off
:: wine-differs: Wine's $P shows the batch file instead of the current directory, and it shows the text after an unknown $ code
subst R: .
pushd R:\
prompt [$Q$$$G$L$B$_$E[1mx$Hy$E[0m$Az$C$F$+$M$S$N$xq]
echo on
rem one
@echo off
pushd R:\
prompt $p$g$+
echo on
rem two
@echo off
popd
prompt
echo on
rem three
@echo off
popd
subst R: /d
echo done
