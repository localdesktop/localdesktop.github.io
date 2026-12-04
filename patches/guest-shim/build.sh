#!/bin/bash
# Build assets/libandrolomiri-shim.so, the LD_PRELOAD shim the Lomiri session loads (see androlomiri-shim.c).
# It is linked against glibc, so build it for the oldest guest (Debian Trixie) and it runs on all.
set -euo pipefail
cd "$(dirname "$0")"
aarch64-linux-gnu-gcc -shared -fPIC -O2 -Wall -Wextra -o ../../assets/libandrolomiri-shim.so androlomiri-shim.c -ldl
aarch64-linux-gnu-strip --strip-unneeded ../../assets/libandrolomiri-shim.so
echo "Wrote assets/libandrolomiri-shim.so"
