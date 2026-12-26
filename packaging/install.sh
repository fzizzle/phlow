#!/usr/bin/env bash
# packaging/install.sh [--prefix DIR] [--force] [--uninstall]
#
# Builds Phlow without its debug info and installs it for this user: the
# program, its entry for launchers and media controls, its icons, and an
# install manifest with checksums. DIR is ~/.local unless said otherwise.
# Nothing needs root.
#
# Install refuses to overwrite a binary, desktop entry or icon not covered by
# the manifest unless --force is given. Reinstalling over an older version
# drops files the new version no longer ships. An install that was interrupted is
# finished by the next one: while files are replaced, the manifest has the
# checksums of the old ones and of the new ones.
#
# --uninstall removes only files that match the manifest and names any it
# leaves behind. Settings, the library's database and the music stay.
#
# Environment: PHLOW_BIN, a program to install instead of building one.
set -euo pipefail

# Resolve relative paths from the caller's directory before changing into the repo.
bin=${PHLOW_BIN:-}
if [ -n "$bin" ] && [[ "$bin" != /* ]]; then bin=${PWD%/}/$bin; fi
target_dir=${CARGO_TARGET_DIR:-}
if [ -n "$target_dir" ] && [[ "$target_dir" != /* ]]; then target_dir=${PWD%/}/$target_dir; fi

cd "$(dirname "$0")/.."
target_dir=${target_dir:-$PWD/target}

usage() { echo "usage: packaging/install.sh [--prefix DIR] [--force] [--uninstall]" >&2; exit 2; }
prefix="" force="" uninstall=""
while [ $# -gt 0 ]; do
  case $1 in
    --prefix) prefix=${2:-}; [ -n "$prefix" ] || usage; shift 2 ;;
    --force) force=1; shift ;;
    --uninstall) uninstall=1; shift ;;
    *) usage ;;
  esac
done
prefix=${prefix:-${HOME:?}/.local}
case $prefix in
  # Launchers look for the program before they read "%%" as one "%".
  *[%]* | *$'\n'*) echo "install: a launcher cannot start a program from $prefix" >&2; exit 2 ;;
  /*) ;;
  *) echo "install: DIR has to start with /" >&2; exit 2 ;;
esac

program=$prefix/bin/phlow
entry=$prefix/share/applications/phlow.desktop
theme=$prefix/share/icons/hicolor
manifest=$prefix/share/phlow/install-manifest
small=(16 24 32 48) large=(64 128 256 512)

planned_rels=(
  "bin/phlow"
  "share/applications/phlow.desktop"
  "share/icons/hicolor/scalable/apps/phlow.svg"
)
for size in "${small[@]}" "${large[@]}"; do
  planned_rels+=("share/icons/hicolor/${size}x$size/apps/phlow.png")
done

pending_new=""
tmp_files=()
cleanup() {
  if [ -n "$pending_new" ]; then rm -f "$pending_new"; fi
  if [ ${#tmp_files[@]} -gt 0 ]; then rm -f "${tmp_files[@]}"; fi
}
trap cleanup EXIT

sha256_of() {
  sha256sum <"$1" | awk '{print $1}'
}

declare -A old_manifest=()
old_rels=()
load_manifest() {
  [ -f "$manifest" ] || return 0
  local line hash rel
  while IFS= read -r line || [ -n "$line" ]; do
    [ -z "$line" ] && continue
    hash=${line%%  *}
    rel=${line#*  }
    [[ "$hash" =~ ^[0-9a-fA-F]{64}$ ]] || continue
    [ -n "$rel" ] && [[ "$rel" != /* ]] && [[ "/$rel/" != */../* ]] || continue
    if [ -z "${old_manifest[$rel]+x}" ]; then
      old_rels+=("$rel")
    fi
    old_manifest[$rel]="${old_manifest[$rel]:-} $hash"
  done <"$manifest"
}

matches_manifest() { # REL
  local rel=$1 target=$prefix/$1
  [ -n "${old_manifest[$rel]+x}" ] || return 1
  [ -f "$target" ] && [ ! -L "$target" ] || return 1
  [[ " ${old_manifest[$rel]} " == *" $(sha256_of "$target") "* ]]
}

# An icon cache that does not know of a change hides it. Most homes have none.
refresh() {
  if [ -f "$theme/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null; then
    gtk-update-icon-cache -qft "$theme" || true
  fi
}

if [ -n "$uninstall" ]; then
  left=()
  if [ -f "$manifest" ]; then
    load_manifest
    for rel in "${old_rels[@]}"; do
      target=$prefix/$rel
      if [ ! -e "$target" ] && [ ! -L "$target" ]; then
        continue
      elif matches_manifest "$rel"; then
        rm -f "$target"
      else
        left+=("$target")
      fi
    done
    rm -f "$manifest"
    rmdir "$prefix/share/phlow" 2>/dev/null || true
    refresh
  else
    for rel in "${planned_rels[@]}"; do
      target=$prefix/$rel
      if [ -e "$target" ] || [ -L "$target" ]; then
        left+=("$target")
      fi
    done
  fi
  if [ ${#left[@]} -gt 0 ]; then
    echo "Left unmanaged or modified files in $prefix:"
    for f in "${left[@]}"; do
      echo "  $f"
    done
  fi
  echo "Phlow is no longer in $prefix. Its settings and library are still there."
  exit 0
fi

load_manifest

if [ -z "$force" ]; then
  for rel in "${planned_rels[@]}"; do
    target=$prefix/$rel
    if [ -e "$target" ] || [ -L "$target" ]; then
      if ! matches_manifest "$rel"; then
        echo "install: refusing to overwrite $target (not covered by $manifest; use --force)" >&2
        exit 1
      fi
    fi
  done
fi

# Puts a file in its place in one step, also over a program that runs.
put() { # MODE FROM TO
  pending_new="$3.new"
  install -D -m "$1" "$2" "$pending_new"
  mv -fT "$pending_new" "$3"
  pending_new=""
}

if [ -z "$bin" ]; then
  nice -n 19 cargo --config packaging/codegen.toml build --profile dist --locked --target-dir "$target_dir" -p phlow-app
  bin=$target_dir/dist/phlow
fi

# The whole path, as a launcher may not look in DIR/bin. A desktop entry has two
# layers of escapes: those of a quoted command, and around them the file's own.
path=${program//\\/\\\\\\\\}
for c in '"' '`' '$'; do path=${path//"$c"/\\\\"$c"}; done
made=$(mktemp)
tmp_files+=("$made")
while IFS= read -r line; do
  if [ "$line" = "Exec=phlow" ]; then line="Exec=\"$path\""; fi
  printf '%s\n' "$line"
done <packaging/phlow.desktop >"$made"

declare -A source_of=(
  [bin/phlow]=$bin
  [share/applications/phlow.desktop]=$made
  [share/icons/hicolor/scalable/apps/phlow.svg]=assets/logo/phlow-app-icon.svg
)
for size in "${small[@]}"; do source_of[share/icons/hicolor/${size}x$size/apps/phlow.png]=packaging/icons/phlow-$size.png; done
for size in "${large[@]}"; do source_of[share/icons/hicolor/${size}x$size/apps/phlow.png]=assets/logo/png/phlow-app-icon-$size.png; done

declare -A new_set=()
new_manifest=$(mktemp)
both_manifest=$(mktemp)
tmp_files+=("$new_manifest" "$both_manifest")
for rel in "${planned_rels[@]}"; do
  new_set[$rel]=1
  printf '%s  %s\n' "$(sha256_of "${source_of[$rel]}")" "$rel"
done >"$new_manifest"
{
  if [ -f "$manifest" ]; then cat "$manifest"; echo; fi
  cat "$new_manifest"
} >"$both_manifest"

put 644 "$both_manifest" "$manifest"
for rel in "${planned_rels[@]}"; do
  mode=644
  if [ "$rel" = bin/phlow ]; then mode=755; fi
  put "$mode" "${source_of[$rel]}" "$prefix/$rel"
done

# Drop files that an older version installed and this version no longer ships.
left=()
for rel in "${old_rels[@]}"; do
  if [ -z "${new_set[$rel]+x}" ]; then
    target=$prefix/$rel
    if [ ! -e "$target" ] && [ ! -L "$target" ]; then
      continue
    elif matches_manifest "$rel"; then
      rm -f "$target"
    else
      left+=("$target")
    fi
  fi
done
put 644 "$new_manifest" "$manifest"
refresh

if [ ${#left[@]} -gt 0 ]; then
  echo "Left modified obsolete files in $prefix:"
  for f in "${left[@]}"; do
    echo "  $f"
  done
fi
echo "Phlow is in $prefix. Start it from a launcher, or with $program"
