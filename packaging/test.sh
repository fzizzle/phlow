#!/usr/bin/env bash
# packaging/test.sh: installs a stand-in for Phlow into a folder of its own and
# takes it out again. Builds nothing and touches nothing else.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
tmp=$(mktemp -d -t phlow-install.XXXXXX)
trap 'rm -rf "$tmp"' EXIT
failed=0
check() { # WHAT FOUND WANTED
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: '$2', not '$3'"; failed=1; fi
}
# Whoever installs may have another home, and none of it is written to.
export HOME=$tmp/home XDG_DATA_HOME=$tmp/elsewhere
mkdir -p "$HOME"
printf '#!/bin/sh\necho "it runs: $*"\nprintf %%s "$0" >"${PHLOW_TOLD:-/dev/null}"\n' >"$tmp/stand-in"
chmod 755 "$tmp/stand-in"

# A folder whose name needs quoting in a desktop entry.
prefix="$tmp/my \"pre\$fix\" \\ \`"
mkdir -p "$prefix/share/applications"
echo theirs >"$prefix/share/applications/other.desktop"
PHLOW_BIN=$tmp/stand-in packaging/install.sh --prefix "$prefix" >"$tmp/said"
entry=$prefix/share/applications/phlow.desktop
check "the program" "$("$prefix/bin/phlow" a b)" "it runs: a b"
if command -v desktop-file-validate >/dev/null; then
  check "the entry is valid" "$(desktop-file-validate "$entry" 2>&1)" ""
  check "so is the one in git" "$(desktop-file-validate packaging/phlow.desktop 2>&1)" ""
fi
# As a launcher starts it. GLib would tell the session bus, so there is none.
if python3 -c 'import gi' 2>/dev/null; then
  PHLOW_TOLD=$tmp/told DBUS_SESSION_BUS_ADDRESS=disabled: python3 - "$entry" <<'PY' >/dev/null || true
import sys
import gi
try:
    gi.require_version("GioUnix", "2.0")
    from gi.repository import GioUnix as unix
except (ImportError, ValueError):
    from gi.repository import Gio as unix
unix.DesktopAppInfo.new_from_filename(sys.argv[1]).launch([], None)
PY
  for _ in $(seq 1 40); do [ -s "$tmp/told" ] && break; sleep 0.05; done
  check "what a launcher starts" "$(cat "$tmp/told" 2>/dev/null)" "$prefix/bin/phlow"
fi
check "the entry's id is the app's" "$(grep -c 'app_id: Some("phlow".into())' crates/phlow-ui/src/shell.rs)" 1
check "no types, as Phlow opens no files" "$(grep -c '^MimeType' "$entry" || true)" 0
for size in 16 24 32 48 64 128 256 512; do
  icon=$prefix/share/icons/hicolor/${size}x$size/apps/phlow.png
  check "an icon of $size px" "$(python3 -c '
import struct, sys
print(*struct.unpack(">II", open(sys.argv[1], "rb").read(24)[16:]))' "$icon")" "$size $size"
done
check "and one to scale" "$(cmp "$prefix/share/icons/hicolor/scalable/apps/phlow.svg" assets/logo/phlow-app-icon.svg && echo same)" same
# Manifest records checksums for every installed file.
manifest=$prefix/share/phlow/install-manifest
check "install writes a manifest" "$([ -f "$manifest" ] && echo yes || echo no)" yes
if [ -f "$manifest" ]; then
  check "manifest covers binary, entry and icons" "$(wc -l <"$manifest")" 11
  check "manifest checksums match" "$( (cd "$prefix" && sha256sum -c --quiet "$manifest" 2>/dev/null && echo ok) || echo bad )" ok
fi

# Once more, over an older version with an extra file: reinstall drops what the new version no longer has.
legacy=$prefix/share/icons/hicolor/96x96/apps/phlow.png
mkdir -p "$(dirname "$legacy")"
printf 'old icon\n' >"$legacy"
if [ -f "$manifest" ]; then
  printf '%s  %s\n' "$(sha256sum <"$legacy" | awk '{print $1}')" "share/icons/hicolor/96x96/apps/phlow.png" >>"$manifest"
fi
PHLOW_BIN=$tmp/stand-in packaging/install.sh --prefix "$prefix" >/dev/null
check "installing again leaves nothing half done" "$(find "$prefix" -name '*.new' | wc -l)" 0
check "reinstall drops obsolete files" "$([ -e "$legacy" ] && echo left || echo gone)" gone

# Uninstall leaves modified files alone and names them.
printf '#!/bin/sh\necho custom\n' >"$prefix/bin/phlow"
chmod 755 "$prefix/bin/phlow"
mkdir -p "$HOME/.config/phlow"
packaging/install.sh --prefix "$prefix" --uninstall >"$tmp/said"
check "uninstall keeps modified binary" "$(cat "$prefix/bin/phlow" 2>/dev/null || true)" $'#!/bin/sh\necho custom'
check "uninstall names the file it left" "$(grep -Fc "$prefix/bin/phlow" "$tmp/said" || true)" 1
check "uninstall removes the rest" "$(find "$prefix" -type f -printf '%f\n' | sort | paste -sd' ')" "other.desktop phlow"

# Clean reinstall with --force, then clean uninstall.
if PHLOW_BIN=$tmp/stand-in packaging/install.sh --prefix "$prefix" >/dev/null 2>&1; then found=0; else found=$?; fi
check "install refuses to overwrite unmanaged binary" "$([ "$found" -ne 0 ] && echo refused || echo overwrote)" refused
check "refusal keeps unmanaged binary intact" "$(cat "$prefix/bin/phlow" 2>/dev/null || true)" $'#!/bin/sh\necho custom'
if PHLOW_BIN=$tmp/stand-in packaging/install.sh --force --prefix "$prefix" >/dev/null 2>&1; then found=0; else found=$?; fi
check "--force exits zero" "$found" 0
if [ -x "$prefix/bin/phlow" ]; then
  check "--force overwrites unmanaged binary" "$("$prefix/bin/phlow" ok)" "it runs: ok"
fi

packaging/install.sh --prefix "$prefix" --uninstall >"$tmp/said"
check "all of it is gone" "$(find "$prefix" -type f -printf '%f ')" "other.desktop "
if packaging/install.sh --prefix "$prefix" --uninstall >/dev/null 2>&1; then found=0; else found=$?; fi
check "taking it out twice does no harm" "$found" 0
check "the settings stay" "$(ls "$HOME/.config")" phlow

# Without a manifest, uninstall touches nothing, and install refuses unmanaged desktop entry or icon.
for target in \
  "bin/phlow" \
  "share/applications/phlow.desktop" \
  "share/icons/hicolor/16x16/apps/phlow.png"
do
  p="$tmp/guard \"\$1\" ${target//\//_}"
  mkdir -p "$(dirname "$p/$target")"
  printf 'keep me\n' >"$p/$target"
  if PHLOW_BIN=$tmp/stand-in packaging/install.sh --prefix "$p" >/dev/null 2>&1; then found=0; else found=$?; fi
  check "install refuses unmanaged $target" "$([ "$found" -ne 0 ] && echo refused || echo overwrote)" refused
  check "unmanaged $target kept after refusal" "$(cmp -s "$p/$target" <(printf 'keep me\n') && echo kept || echo changed)" kept
  packaging/install.sh --prefix "$p" --uninstall >/dev/null 2>&1 || true
  check "uninstall without manifest keeps $target" "$(cmp -s "$p/$target" <(printf 'keep me\n') && echo kept || echo changed)" kept
  rm -rf "$p"
done

# Failed copy leaves no .new file behind.
fail_mv="$tmp/fail-mv"
mkdir -p "$fail_mv"
printf '#!/bin/sh\nexit 1\n' >"$fail_mv/mv"
chmod 755 "$fail_mv/mv"
fail_prefix="$tmp/fail \"\$dir\""
if PATH="$fail_mv:$PATH" PHLOW_BIN=$tmp/stand-in packaging/install.sh --prefix "$fail_prefix" >/dev/null 2>&1; then found=0; else found=$?; fi
check "failed copy exits non-zero" "$([ "$found" -ne 0 ] && echo failed || echo ok)" failed
check "failed copy cleans up .new file" "$(find "$fail_prefix" -name '*.new' | wc -l)" 0

# An install that is killed half-way. This mv kills whoever runs it the fifth
# time, when some files are the new ones and some are not.
kill_mv="$tmp/kill-mv"
mkdir -p "$kill_mv"
cat >"$kill_mv/mv" <<'SH'
#!/bin/sh
echo x >>"$PHLOW_MOVES"
if [ "$(wc -l <"$PHLOW_MOVES")" -ge 5 ]; then kill -KILL "$PPID"; exit 1; fi
exec /usr/bin/mv "$@"
SH
chmod 755 "$kill_mv/mv"
for n in 1 2 3; do printf '#!/bin/sh\necho "version %s"\n' "$n" >"$tmp/version-$n"; chmod 755 "$tmp/version-$n"; done
half() { # PREFIX PROGRAM: an install that is killed
  : >"$tmp/moves"
  if PHLOW_MOVES=$tmp/moves PATH="$kill_mv:$PATH" PHLOW_BIN=$2 packaging/install.sh --prefix "$1" >/dev/null 2>&1; then echo ended; else echo killed; fi
}
for before in nothing "an older version"; do
  p="$tmp/half \"\$1\" $before"
  if [ "$before" != nothing ]; then PHLOW_BIN=$tmp/version-1 packaging/install.sh --prefix "$p" >/dev/null; fi
  check "killed over $before" "$(half "$p" "$tmp/version-2" 2>/dev/null)" killed
  check "the program of that install is there" "$("$p/bin/phlow")" "version 2"
  # The next try may be with yet another build.
  if PHLOW_BIN=$tmp/version-3 packaging/install.sh --prefix "$p" >/dev/null 2>&1; then found=0; else found=$?; fi
  check "killed over $before, the next try goes through" "$found" 0
  check "and is complete" "$("$p/bin/phlow"), $(cd "$p" && sha256sum -c --quiet share/phlow/install-manifest 2>&1 && wc -l <share/phlow/install-manifest)" "version 3, 11"
  half "$p" "$tmp/version-2" >/dev/null 2>&1
  packaging/install.sh --prefix "$p" --uninstall >/dev/null
  check "killed over $before, it can be taken out" "$(find "$p" -type f ! -name '*.new' -printf '%f ')" ""
done
p="$tmp/half-theirs"
mkdir -p "$p/share/icons/hicolor/512x512/apps"
echo theirs >"$p/share/icons/hicolor/512x512/apps/phlow.png"
PHLOW_MOVES=$tmp/moves PATH="$kill_mv:$PATH" PHLOW_BIN=$tmp/version-1 packaging/install.sh --force --prefix "$p" >/dev/null 2>&1 || true
if PHLOW_BIN=$tmp/version-1 packaging/install.sh --prefix "$p" >/dev/null 2>&1; then found=0; else found=$?; fi
check "a file that a killed install had not come to is still theirs" "$found $(cat "$p/share/icons/hicolor/512x512/apps/phlow.png")" "1 theirs"

# Relative PHLOW_BIN is resolved before install.sh changes directory.
rel_prefix="$tmp/rel \"\$dir\""
if (cd "$tmp" && PHLOW_BIN=stand-in "$repo/packaging/install.sh" --prefix "$rel_prefix" >/dev/null 2>&1); then found=0; else found=$?; fi
check "relative PHLOW_BIN works" "$found" 0
if [ -x "$rel_prefix/bin/phlow" ]; then
  check "relative PHLOW_BIN installed right program" "$("$rel_prefix/bin/phlow" hi)" "it runs: hi"
fi

# Without PHLOW_BIN, cargo build receives --target-dir explicitly and installs from it.
fake_bin="$tmp/fake bin"
mkdir -p "$fake_bin"
cat >"$fake_bin/cargo" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
td=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--target-dir" ]; then td=${2:-}; shift 2; else shift; fi
done
if [ -z "$td" ]; then
  echo "missing --target-dir" >&2
  exit 9
fi
mkdir -p "$td/dist"
printf "#!/bin/sh\ncat <<'EOF'\nbuilt in %s\nEOF\n" "$td" >"$td/dist/phlow"
chmod 755 "$td/dist/phlow"
SH
chmod 755 "$fake_bin/cargo"
td_prefix="$tmp/td \"\$dir\""
custom_td="$tmp/custom target \$dir"
if (cd "$tmp" && PATH="$fake_bin:$PATH" CARGO_TARGET_DIR="$custom_td" "$repo/packaging/install.sh" --prefix "$td_prefix" >/dev/null 2>&1); then found=0; else found=$?; fi
check "cargo build passes --target-dir" "$found" 0
if [ -x "$td_prefix/bin/phlow" ]; then
  check "installed from explicit --target-dir" "$("$td_prefix/bin/phlow")" "built in $custom_td"
fi

# Without a prefix it goes where the user's own programs are.
PHLOW_BIN=$tmp/stand-in packaging/install.sh >/dev/null
check "the user's own place" "$(cd "$HOME" && find .local -type f \( -name 'phlow*' -o -name 'install-manifest' \) -not -path '*/icons/*' | sort | paste -sd' ')" \
  ".local/bin/phlow .local/share/applications/phlow.desktop .local/share/phlow/install-manifest"
check "and nowhere else" "$(ls "$tmp/elsewhere" 2>/dev/null)" ""
for wrong in "--prefix" "--prefix relative" "--prefix /100%" "--what"; do
  # shellcheck disable=SC2086
  if packaging/install.sh $wrong >/dev/null 2>&1; then found=0; else found=$?; fi
  check "\"$wrong\" is refused" "$found" 2
done
exit $failed
