#!/usr/bin/env bash
set -euo pipefail

archive="${1:-}"
expected="${2:-}"

fail() {
  echo "release archive contract failed: $*" >&2
  exit 1
}

if [[ -z "$archive" || -z "$expected" ]]; then
  fail "usage: $0 <archive.tar.gz|archive.zip> <dtcode|dtcode.exe>"
fi
[[ -f "$archive" ]] || fail "archive not found: $archive"
[[ "$expected" == "dtcode" || "$expected" == "dtcode.exe" ]] \
  || fail "unexpected binary name: $expected"

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

case "$archive" in
  *.tar.gz|*.tgz)
    entries="$(tar -tzf "$archive")" || fail "cannot list tar archive"
    [[ "$entries" == "$expected" ]] \
      || fail "tar must contain only root-level $expected; got: ${entries//$'\n'/, }"
    member_type="$(tar -tvzf "$archive" | cut -c1)"
    [[ "$member_type" == "-" ]] || fail "$expected must be a regular file"
    tar -xzf "$archive" -C "$tmp_dir"
    [[ -x "$tmp_dir/$expected" ]] || fail "$expected is missing its executable bit"
    ;;
  *.zip)
    if command -v 7z >/dev/null 2>&1; then
      entries="$(
        7z l -slt -- "$archive" \
          | awk '/^----------$/ { in_files = 1; next } in_files && /^Path = / { sub(/^Path = /, ""); print }'
      )"
      [[ "$entries" == "$expected" ]] \
        || fail "zip must contain only root-level $expected; got: ${entries//$'\n'/, }"
      7z x -y "-o$tmp_dir" -- "$archive" >/dev/null
    elif command -v unzip >/dev/null 2>&1; then
      entries="$(unzip -Z1 "$archive")"
      [[ "$entries" == "$expected" ]] \
        || fail "zip must contain only root-level $expected; got: ${entries//$'\n'/, }"
      unzip -q "$archive" -d "$tmp_dir"
    else
      fail "7z or unzip is required to verify zip assets"
    fi
    ;;
  *)
    fail "unsupported archive format: $archive"
    ;;
esac

[[ -f "$tmp_dir/$expected" && ! -L "$tmp_dir/$expected" ]] \
  || fail "$expected must extract as a regular file"
[[ -s "$tmp_dir/$expected" ]] || fail "$expected must not be empty"

echo "release archive contract ok: $archive -> $expected"
