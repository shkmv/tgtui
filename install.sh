#!/bin/sh
# Устанавливает tgtui из этого каталога через cargo install или удаляет его.
# Файлы настроек оболочки не меняются.
# -ef есть в dash, bash, zsh и busybox sh, хотя POSIX его не требует.
# shellcheck disable=SC3013
set -euf

usage() {
	echo "Использование: ./install.sh [--uninstall]"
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
	echo "cargo не найден. Установите Rust: https://rustup.rs" >&2
	exit 1
fi

# Корень задаётся явно, поэтому install.root из настроек Cargo не учитывается.
root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-${HOME:?}/.cargo}}
case $root in
/*) ;;
*) root=$(pwd)/$root ;;
esac
bin=$root/bin

if [ "${1-}" = --uninstall ]; then
	cargo uninstall --root "$root" tgtui
	echo "Сессия и сводки в ~/.local/share/tgtui не удалены."
	exit 0
fi

CDPATH='' cd -- "$(dirname -- "$0")"
# Путь всегда переустанавливается, поэтому повторный запуск ставит локальные правки.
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
	echo "Каталог $bin не входит в PATH. Добавьте его сами, например:"
	echo "  export PATH=\"$bin:\$PATH\""
fi

found=$(command -v tgtui || true)
if [ -n "$found" ] && ! [ "$found" -ef "$bin/tgtui" ]; then
	echo "Внимание: в PATH раньше находится другой tgtui: $found"
fi
echo "Запуск: tgtui  (при первом запуске спросит api_id и api_hash с https://my.telegram.org/apps)"
