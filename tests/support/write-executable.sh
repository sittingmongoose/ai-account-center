#!/bin/sh
set -eu
umask 077
path=$1
case $path in
    -*) path=./$path ;;
esac
/bin/cat > "$path"
/bin/chmod "$2" "$path"
