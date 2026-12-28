#!/bin/sh
# Installs tgtui from this directory with cargo install, or removes it.
# Shell configuration files are not changed.
# -ef works in dash, bash, zsh and busybox sh, though POSIX does not require it.
# shellcheck disable=SC3013
set -euf

usage() {
	echo "Usage: ./install.sh [--uninstall]"
}

if [ "$#" -gt 1 ]; then
	usage >&2
	exit 2
fi

case ${1-} in
"" | --uninstall) ;;
-h | --help)
	usage
	exit 0
	;;
*)
	usage >&2
	exit 2
	;;
esac

if ! command -v cargo >/dev/null 2>&1; then
	echo "cargo not found. Install Rust: https://rustup.rs" >&2
	exit 1
fi

# The root is passed explicitly, so install.root from the Cargo config is ignored.
root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-${HOME:?}/.cargo}}
case $root in
/*) ;;
*) root=$(pwd)/$root ;;
esac
bin=$root/bin

if [ "${1-}" = --uninstall ]; then
	cargo uninstall --root "$root" tgtui
	echo "The session and summaries in ~/.local/share/tgtui were kept."
	exit 0
fi

CDPATH='' cd -- "$(dirname -- "$0")"
# A path is always reinstalled, so running this again installs local changes.
cargo install --locked --root "$root" --path .

in_path=
old_ifs=$IFS
IFS=:
for dir in ${PATH-}; do
	if [ -n "$dir" ] && [ "$dir" -ef "$bin" ]; then
		in_path=1
	fi
done
IFS=$old_ifs
if [ -z "$in_path" ]; then
	echo "$bin is not in PATH. Add it yourself, for example:"
	echo "  export PATH=\"$bin:\$PATH\""
fi

found=$(command -v tgtui || true)
if [ -n "$found" ] && ! [ "$found" -ef "$bin/tgtui" ]; then
	echo "Warning: another tgtui comes first in PATH: $found"
fi
echo "Run: tgtui  (the first run asks for api_id and api_hash from https://my.telegram.org/apps)"
