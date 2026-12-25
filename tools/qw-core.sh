#!/bin/sh
# Fast, low-memory checks for the QW core crate on the Linux build host.
# Usage: tools/qw-core.sh check [extra cargo args...]
#        tools/qw-core.sh lint
#        tools/qw-core.sh test [filter]
#        tools/qw-core.sh fmt [files...]
#
# The fast profile drops debug info and uses the toolchain's bundled lld, which roughly halves the
# time to rebuild and link arke-core tests on the 2-core cloud host. The cache lives outside the
# worktree so it survives source cleanups and does not bloat the packaged source tree.

set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"

export PATH="${HOME}/.cargo/bin:${PATH}"
export CARGO_TARGET_DIR="${QW_TARGET_DIR:-${HOME}/qw-fast-target}"
export CARGO_INCREMENTAL=1
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_TEST_DEBUG=0

if [ "$(uname -s)" = "Linux" ]; then
  host=$(rustc -vV | sed -n 's/^host: //p')
  lld_dir="$(rustc --print sysroot)/lib/rustlib/${host}/bin/gcc-ld"
  if [ -x "${lld_dir}/ld.lld" ]; then
    # GCC drivers look up ld.lld through PATH when asked with -fuse-ld=lld.
    export PATH="${lld_dir}:${PATH}"
    case " ${RUSTFLAGS:-} " in
      *"-fuse-ld=lld"*) ;;
      *) export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-fuse-ld=lld" ;;
    esac
  fi
fi

cmd=${1:-check}
[ "$#" -gt 0 ] && shift

case "$cmd" in
  check)
    cargo check -p arke-core --lib --tests --message-format=short "$@"
    ;;
  lint)
    cargo clippy -p arke-core --lib --tests --no-deps --message-format=short "$@"
    ;;
  test)
    filter=${1:-desktop::}
    [ "$#" -gt 0 ] && shift
    cargo test -p arke-core --lib "$filter" --quiet "$@"
    ;;
  fmt)
    if [ "$#" -gt 0 ]; then
      rustfmt --edition 2024 "$@"
    else
      cargo fmt --all -- --check
    fi
    ;;
  *)
    echo "usage: $0 <check|lint|test|fmt> [args...]" >&2
    exit 2
    ;;
esac