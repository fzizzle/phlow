#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LIB_DIR="$SCRIPT_DIR/lib"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

rm -rf "$LIB_DIR"
mkdir -p \
  "$LIB_DIR/Alpha/Fixture One" \
  "$LIB_DIR/Beta/Two CD1" \
  "$LIB_DIR/Beta/Two CD2" \
  "$LIB_DIR/Various/Mix" \
  "$LIB_DIR/Élan/Café" \
  "$LIB_DIR/Loose"

# 600x600 solid blue PNG cover for Alpha/Fixture One
COVER_PNG="$TMP_DIR/alpha-cover.png"
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "color=c=0x3050a0:s=600x600:d=1" \
  -frames:v 1 \
  -map_metadata -1 -fflags +bitexact -flags:v +bitexact \
  "$COVER_PNG"

# 300x300 solid cover JPEG for Beta/Two CD1/folder.jpg
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "color=c=0xa05030:s=300x300:d=1" \
  -frames:v 1 -q:v 5 \
  -map_metadata -1 -fflags +bitexact -flags:v +bitexact \
  "$LIB_DIR/Beta/Two CD1/folder.jpg"

# Helper: generate a 44,100-sample MP3 via libmp3lame (with LAME/Xing gapless header)
# Usage: make_mp3 <freq_hz> <out_path> [extra ffmpeg args...]
make_mp3() {
  local freq="$1"
  local out="$2"
  shift 2
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "sine=frequency=${freq}:sample_rate=44100:duration=2" \
    "$@" \
    -af "atrim=end_sample=44100" \
    -c:a libmp3lame -b:a 128k -write_xing 1 -write_id3v1 0 \
    -fflags +bitexact \
    "$out"
}

# Alpha / Fixture One: 3 MP3 tracks, 44,100 samples each, LAME header, MBIDs, embedded 600x600 PNG cover
MB_ALBUM_ID="11111111-1111-1111-1111-111111111111"
MB_ARTIST_ID="22222222-2222-2222-2222-222222222222"

for n in 1 2 3; do
  freq=$((440 + (n - 1) * 110))
  out="$LIB_DIR/Alpha/Fixture One/0${n}.mp3"
  extra_meta=()
  if [[ "$n" -eq 1 ]]; then
    extra_meta+=(-metadata "composer=Composer A")
  fi
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "sine=frequency=${freq}:sample_rate=44100:duration=2" \
    -i "$COVER_PNG" \
    -map 0:a -map 1:v \
    -af "atrim=end_sample=44100" \
    -c:a libmp3lame -b:a 128k -write_xing 1 -id3v2_version 4 -write_id3v1 0 \
    -c:v copy -disposition:v:0 attached_pic \
    -map_metadata -1 -fflags +bitexact \
    -metadata:s:v title="Album cover" \
    -metadata:s:v comment="Cover (front)" \
    -metadata "title=Fixture One ${n}" \
    -metadata "artist=Alpha" \
    -metadata "album_artist=Alpha" \
    -metadata "album=Fixture One" \
    -metadata "track=${n}/3" \
    -metadata "date=2001" \
    -metadata "MusicBrainz Album Id=${MB_ALBUM_ID}" \
    -metadata "MusicBrainz Artist Id=${MB_ARTIST_ID}" \
    -metadata "MusicBrainz Album Artist Id=${MB_ARTIST_ID}" \
    "${extra_meta[@]}" \
    "$out"
done

# Beta / Two CD1 & CD2: FLAC 48,000 Hz, exactly 48,000 samples, no MBID, no embedded art
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=2" \
  -af "atrim=end_sample=48000" \
  -c:a flac -compression_level 8 \
  -map_metadata -1 -fflags +bitexact \
  -metadata "TITLE=Fixture Two 1" \
  -metadata "ARTIST=Beta" \
  -metadata "ALBUM=Fixture Two (Disc 1)" \
  -metadata "TRACKNUMBER=1" \
  -metadata "DISCNUMBER=1" \
  "$LIB_DIR/Beta/Two CD1/01.flac"

ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "sine=frequency=550:sample_rate=48000:duration=2" \
  -af "atrim=end_sample=48000" \
  -c:a flac -compression_level 8 \
  -map_metadata -1 -fflags +bitexact \
  -metadata "TITLE=Fixture Two 2" \
  -metadata "ARTIST=Beta" \
  -metadata "ALBUM=Fixture Two (Disc 2)" \
  -metadata "TRACKNUMBER=1" \
  -metadata "DISCNUMBER=2" \
  "$LIB_DIR/Beta/Two CD2/01.flac"

# Various / Mix: 2 MP3 tracks, compilation TCMP=1, no album artist
make_mp3 440 "$LIB_DIR/Various/Mix/01.mp3" \
  -id3v2_version 4 -map_metadata -1 \
  -metadata "title=Mix 1" \
  -metadata "artist=Gamma" \
  -metadata "album=Mix" \
  -metadata "track=1/2" \
  -metadata "compilation=1"

make_mp3 550 "$LIB_DIR/Various/Mix/02.mp3" \
  -id3v2_version 4 -map_metadata -1 \
  -metadata "title=Mix 2" \
  -metadata "artist=Delta" \
  -metadata "album=Mix" \
  -metadata "track=2/2" \
  -metadata "compilation=1"

# Élan / Café: MP3 with diacritics
make_mp3 440 "$LIB_DIR/Élan/Café/01.mp3" \
  -id3v2_version 4 -map_metadata -1 \
  -metadata "title=Naïve Song" \
  -metadata "artist=Élan" \
  -metadata "album=Café" \
  -metadata "track=1/1"

# Loose / untagged.mp3: MP3 with no tags at all
make_mp3 440 "$LIB_DIR/Loose/untagged.mp3" \
  -id3v2_version 0 -map_metadata -1

# Loose / broken.mp3: 4 KiB of fixed repeated non-audio bytes
printf 'NOTAUDIO%.0s' {1..512} > "$LIB_DIR/Loose/broken.mp3"

# ogg/: one Ogg file that Phlow plays, and one that it has no decoder for. Not
# in lib/, whose songs are counted by many tests.
OGG_DIR="$SCRIPT_DIR/ogg"
rm -rf "$OGG_DIR"
mkdir -p "$OGG_DIR"
for codec in vorbis opus; do
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=0.2" \
    -ac 1 -b:a 32k -c:a "lib${codec}" \
    -map_metadata -1 \
    -metadata "TITLE=Tone ${codec}" \
    -metadata "ARTIST=Ogg" \
    -metadata "ALBUM=Tones" \
    -f ogg "$OGG_DIR/${codec}.ogg"
done
