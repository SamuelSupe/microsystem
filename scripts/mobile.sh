#!/usr/bin/env bash
# xtask embeds build/bootfs.cpio at compile time. Keep the complete mobile
# build (including its seed disk) apart from desktop and serial artifacts.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ! -d /opt/orbstack-guest && ! -f /.dockerenv ]]; then
    echo "Use a local OrbStack Linux machine or container." >&2
    exit 1
fi
export ARCH=aarch64
export MICROSYSTEM_MOBILE=${MICROSYSTEM_MOBILE:-2}
case "$MICROSYSTEM_MOBILE" in 1|2) ;; *) echo "mobile scale must be 1 or 2" >&2; exit 2;; esac
unset CARGO_TARGET_DIR MICROSYSTEM_DISK_PATH
case "${1:-build}" in
    build|run) ;;
    test) export MICROSYSTEM_DISK_PATH=build/mobile-test-seed.img ;;
    *) echo "expected build, run or test" >&2; exit 2 ;;
esac
work="target/mobile/$MICROSYSTEM_MOBILE"
mkdir -p "$work"
exec 9>"$work/build.lock"
flock -n 9 || { echo "mobile workspace is in use" >&2; exit 1; }
cp -a .cargo Cargo.toml Cargo.lock rust-toolchain.toml assets crates services scripts xtask "$work/"
cd "$work"
cargo run --locked -p xtask -- build
case "${1:-build}" in
    build) ;;
    run) exec target/debug/xtask gui ;;
    test) shift; exec python3 scripts/mobile-qemu.py "$@" ;;
esac
