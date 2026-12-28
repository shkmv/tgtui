#!/bin/sh
# Prints the license texts of the crates used for the given target, then of musl.
# licenses/ holds the texts of projects that leave them out of their crates.
set -eu
here=$(dirname "$0")
meta=$(mktemp)
trap 'rm -f "$meta"' EXIT
cargo metadata --locked --format-version 1 --filter-platform "$1" >"$meta"
jq -r '.packages[] | select(.source) | [.name, .version, .license // "see below", .repository // "-", .manifest_path] | join("|")' "$meta" |
	while IFS='|' read -r name version license url manifest; do
		printf '==== %s %s\nLicense: %s\nSource: %s\n\n' "$name" "$version" "$license" "$url"
		text=$(find "$(dirname "$manifest")" -maxdepth 1 -type f \
			\( -iname 'license*' -o -iname 'licence*' -o -iname 'copying*' -o -iname 'notice*' -o -iname 'unlicense*' \) \
			-exec cat {} +)
		if [ -z "$text" ]; then
			text=$(cat "$here/licenses/${name%%-*}") || {
				echo "No license text for $name" >&2
				exit 1
			}
		fi
		printf '%s\n\n' "$text"
	done
printf '==== musl\n\n'
cat /usr/share/doc/musl/copyright
