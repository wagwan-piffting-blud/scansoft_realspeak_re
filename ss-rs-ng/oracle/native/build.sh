#!/bin/sh
# build.sh -- 32-bit rs_native.exe (vendor engine driver, dev only), from
# Linux with mingw-w64; it runs under Wine. build.bat is the MSVC build.
#
#     sh build.sh        -> build/rs_native.exe
set -eu
cd "$(dirname "$0")"
mkdir -p build
i686-w64-mingw32-gcc -O2 -Wall -Wextra -Werror -Wno-pointer-to-int-cast -Wno-int-to-pointer-cast \
    -static -o build/rs_native.exe rs_native.c -lpsapi
echo "build: OK -> build/rs_native.exe"
