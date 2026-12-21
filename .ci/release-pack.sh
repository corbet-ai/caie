#!/usr/bin/env bash
# The package file of the caie library, made by the release run (`cidr release build`; the tests ran on the commit):
#   a deterministic source archive of the whole crate, named caie-<version>-src.tar.gz, left in CIDR_RELEASE_DIR.
# The version and the output directory come from the release run; promotion adds SHA256SUMS.
set -euo pipefail
: "${CIDR_RELEASE_DIR:?run by cidr release build}"
: "${CIDR_RELEASE_VERSION:?run by cidr release build}"
: "${CIDR_RELEASE_PROGRAM:?run by cidr release build}"
if [ "$CIDR_RELEASE_PROGRAM" != "caie" ]; then
  echo "CIDR_RELEASE_PROGRAM=$CIDR_RELEASE_PROGRAM names no released program" >&2
  exit 1
fi
root=$(git rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$root" archive HEAD | tar -x -C "$work"
export CARGO_TARGET_DIR="$work/target"
# No compiler wrapper of the job's environment may touch the release's bytes.
export RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER='' CARGO_BUILD_RUSTC_WRAPPER='' CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER=''
crate_version=$(cd "$work" && cargo pkgid -p cai-e | sed 's/.*[#@]//')
if [ "$crate_version" != "$CIDR_RELEASE_VERSION" ]; then
  echo "Cargo.toml does not say version $CIDR_RELEASE_VERSION (says $crate_version)" >&2
  exit 1
fi
# The toolchain is part of what the checksum means: say which one made this file.
rustc -vV >&2
commit_ts=$(git -C "$root" log -1 --format=%ct HEAD)
out="$CIDR_RELEASE_DIR/caie-${CIDR_RELEASE_VERSION}-src.tar.gz"
# Use the commit's timestamp and `gzip -n` (no embedded mtime/filename) so rebuilds are byte-for-byte identical.
git -C "$root" archive --format=tar --mtime="@$commit_ts" --prefix="caie-$CIDR_RELEASE_VERSION/" "HEAD" \
  | gzip -n > "$out"
