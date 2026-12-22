#!/usr/bin/env bash
set -euo pipefail

usage="usage: scripts/lib/pack-symbols.sh [--app] <Chromium Framework.framework | Ardia.app> <dSYM dir> <symbols archive> <uuids file> | scripts/lib/pack-symbols.sh [--app] --match-only <bundles file> <Chromium Framework.framework | Ardia.app> <dSYM dir> <uuids part> | scripts/lib/pack-symbols.sh --pack-only <bundles file> <dSYM dir> <symbols archive> <uuids part> <uuids file>"
mode=framework
phase=all
bundles_file=""
while [ $# -gt 0 ]; do
  case "$1" in
    --app) mode=app; shift ;;
    --match-only) phase=match; bundles_file="${2:?$usage}"; shift 2 ;;
    --pack-only) phase=pack; bundles_file="${2:?$usage}"; shift 2 ;;
    *) break ;;
  esac
done
die() { echo "error: $*" >&2; exit 1; }
asset_limit=$((2 * 1024 * 1024 * 1024))

pack_bundles() {
  local dsyms_dir=$1 bundles=$2 archive_out=$3 uuids_part=$4 uuids_out=$5 bundles_abs size
  bundles_abs="$(cd "$(dirname "$bundles")" && pwd -P)/$(basename "$bundles")"
  (cd "$dsyms_dir" && COPYFILE_DISABLE=1 tar -cf - -T "$bundles_abs") | xz -T0 -3 >"$archive_out"
  size="$(wc -c <"$archive_out" | tr -d ' ')"
  [ "$size" -lt "$asset_limit" ] || die "$(basename "$archive_out") is $size bytes, over GitHub's 2 GiB limit for a release asset"
  mv "$uuids_part" "$uuids_out"
  echo "    $(wc -l <"$uuids_out" | tr -d ' ') images in $(wc -l <"$bundles_abs" | tr -d ' ') dSYMs: $(basename "$archive_out") ($((size / 1048576)) MB), $(basename "$uuids_out")"
}

if [ "$phase" = pack ]; then
  dsyms="${1:?$usage}"
  archive="${2:?$usage}"
  uuids_part="${3:?$usage}"
  uuids="${4:?$usage}"
  [ -d "$dsyms" ] || die "no dSYM folder at $dsyms"
  [ -f "$bundles_file" ] || die "no bundles list at $bundles_file"
  [ -f "$uuids_part" ] || die "no staged UUIDs file at $uuids_part"
  dsyms="$(cd "$dsyms" && pwd -P)"
  trap 'rm -f "$uuids_part"' EXIT
  pack_bundles "$dsyms" "$bundles_file" "$archive" "$uuids_part" "$uuids"
  exit 0
fi

bundle="${1:?$usage}"
dsyms="${2:?$usage}"
if [ "$phase" = match ]; then
  uuids_part="${3:?$usage}"
  archive=""
  uuids=""
else
  archive="${3:?$usage}"
  uuids="${4:?$usage}"
  uuids_part="$uuids.part"
fi

if [ "$mode" = app ]; then
  imageroot="$(cd "$bundle" 2>/dev/null && pwd -P)" || die "no app at $bundle"
  required="Contents/MacOS/Ardia"
  label="Ardia"
  hint="pack the dSYMs of the archive that made this app"
  [ -f "$imageroot/$required" ] || die "$bundle holds no $required"
else
  imageroot="$(cd "$bundle/Versions/Current" 2>/dev/null && pwd -P)" || die "no framework at $bundle"
  required="Chromium Framework"
  label="Chromium Framework"
  hint="pack the dSYMs of the build that made this framework (is_official_build writes them beside it)"
  [ -f "$imageroot/$required" ] || die "$bundle holds no Chromium Framework"
fi
[ -d "$dsyms" ] || die "no dSYM folder at $dsyms"
dsyms="$(cd "$dsyms" && pwd -P)"
scratch="$(mktemp -d)"
keep_staged=0
cleanup() {
  rm -rf "$scratch"
  [ "$keep_staged" = 1 ] || rm -f "$uuids_part"
}
trap cleanup EXIT

uuid_rows() { dwarfdump --uuid "$1" 2>/dev/null | awk '/^UUID: / { arch = $3; gsub(/[()]/, "", arch); print tolower($2) "\t" arch }'; }

(cd "$dsyms" && find . -path '*.dSYM/Contents/Resources/DWARF/*' -type f | sed 's|^\./||' | LC_ALL=C sort) >"$scratch/dwarf"
while IFS= read -r rel; do
  { uuid_rows "$dsyms/$rel" || true; } | awk -v rel="$rel" '{ print $0 "\t" rel }'
done <"$scratch/dwarf" >"$scratch/available"

if [ "$mode" = app ]; then
  echo "$required" >"$scratch/images"
  if [ -d "$imageroot/Contents/Helpers" ]; then
    (cd "$imageroot" && find Contents/Helpers -type f -perm -u+x | LC_ALL=C sort) >>"$scratch/images"
  fi
else
  (cd "$imageroot" && find . -type f \( -perm -u+x -o -name '*.dylib' \) | sed 's|^\./||' | LC_ALL=C sort) >"$scratch/images"
fi
: >"$uuids_part"
unmatched=()
while IFS= read -r image; do
  rows="$(uuid_rows "$imageroot/$image" || true)"
  if [ -z "$rows" ]; then
    [ "$image" != "$required" ] || die "dwarfdump found no UUID in $imageroot/$image"
    continue
  fi
  while IFS=$'\t' read -r id arch; do
    dwarf="$(awk -F '\t' -v u="$id" -v a="$arch" '$1 == u && $2 == a { print $3; exit }' "$scratch/available")"
    if [ -n "$dwarf" ]; then
      printf '%s\t%s\t%s\n' "$id" "$arch" "$dwarf" >>"$uuids_part"
    elif [ "$image" = "$required" ]; then
      die "no dSYM in $dsyms holds $label's UUID $id ($arch): $hint"
    else
      unmatched+=("$image")
    fi
  done <<<"$rows"
done <"$scratch/images"

cut -f 3 "$uuids_part" | sed 's|\.dSYM/.*|.dSYM|' | LC_ALL=C sort -u >"$scratch/bundles"
if [ "$phase" = match ]; then
  cp "$scratch/bundles" "$bundles_file"
  keep_staged=1
  [ "${#unmatched[@]}" = 0 ] || echo "warning: no dSYM for ${unmatched[*]}: their frames stay unnamed" >&2
  exit 0
fi
pack_bundles "$dsyms" "$scratch/bundles" "$archive" "$uuids_part" "$uuids"
[ "${#unmatched[@]}" = 0 ] || echo "warning: no dSYM for ${unmatched[*]}: their frames stay unnamed" >&2
