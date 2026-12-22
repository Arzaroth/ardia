#!/usr/bin/env bash
set -euo pipefail

if [[ $1 == unpack ]]; then
  rm -f "$RUNNER_TEMP/cargo-cache-restore/zstd"
fi

archive=target/cargo-cache.tar
native_tar="$(cygpath -u "${SYSTEMROOT:-C:/Windows}")/System32/tar.exe"
windows_tar() {
  if [[ ! -x $native_tar ]] || ! "$native_tar" "$@"; then
    tar "$@"
  fi
}

drain_after() {
  local rc=0
  "$@" || rc=$?
  cat >/dev/null || true
  return "$rc"
}

resolve_zstd() {
  if [[ ${ZSTD_BIN+x} == x ]]; then
    [[ -n $ZSTD_BIN && -x $ZSTD_BIN ]] && printf '%s\n' "$ZSTD_BIN"
    return 0
  fi
  if command -v zstd.exe >/dev/null 2>&1; then
    printf '%s\n' "zstd.exe"
    return 0
  fi
  if [[ -x /c/ProgramData/chocolatey/bin/zstd.exe ]]; then
    printf '%s\n' "/c/ProgramData/chocolatey/bin/zstd.exe"
    return 0
  fi
  return 0
}

zstd_bin=$(resolve_zstd)

same_windows_drive() {
  local src_win dst_win src_drive dst_drive
  src_win=$(cygpath -aw "$1" 2>/dev/null) || return 0
  dst_win=$(cygpath -aw "$2" 2>/dev/null) || return 0
  [[ $src_win == [A-Za-z]:* && $dst_win == [A-Za-z]:* ]] || return 0
  src_drive=$(printf '%s' "${src_win%%:*}" | tr '[:upper:]' '[:lower:]')
  dst_drive=$(printf '%s' "${dst_win%%:*}" | tr '[:upper:]' '[:lower:]')
  [[ $src_drive == "$dst_drive" ]]
}

robocopy_dir() {
  local src_win dst_win rc=0
  mkdir -p "$2"
  src_win=$(cygpath -aw "$1")
  dst_win=$(cygpath -aw "$2")
  MSYS_NO_PATHCONV=1 robocopy.exe "$src_win" "$dst_win" /E /IS /IT /MT:8 /COPY:DAT /DCOPY:DAT /NFL /NDL /NJH /NJS /NP /R:2 /W:1 >/dev/null || rc=$?
  (( rc < 8 ))
}

merge_dir() {
  local src="$1" dest="$2" entry name
  while IFS= read -r -d '' entry; do
    name=$(basename "$entry")
    if [[ ! -L $entry && -d $entry && ! -L $dest/$name && -d $dest/$name ]]; then
      merge_dir "$entry" "$dest/$name"
    else
      if [[ -e $dest/$name || -L $dest/$name ]]; then
        rm -rf "${dest:?}/${name:?}"
      fi
      mv "$entry" "$dest/$name"
    fi
  done < <(find "$src" -mindepth 1 -maxdepth 1 -print0)
}

restore_dir() {
  local src="$1" dest="$2" parent
  parent=$(dirname "$dest")
  mkdir -p "$parent"
  if command -v robocopy.exe >/dev/null 2>&1 && ! same_windows_drive "$src" "$parent"; then
    if robocopy_dir "$src" "$dest"; then
      return 0
    fi
  fi
  if [[ -d $dest ]] && ! rmdir "$dest" 2>/dev/null; then
    merge_dir "$src" "$dest"
  else
    mv "$src" "$dest"
  fi
}

if [[ $1 == unpack && -f $archive.zst ]]; then
  archive+=.zst
fi

ready=""
if [[ $1 == unpack && -d .cargo-cache-restore/ready ]]; then
  ready=".cargo-cache-restore/ready"
elif [[ $1 == unpack && -n ${GITHUB_WORKSPACE:-} && -d $GITHUB_WORKSPACE/.cargo-cache-restore/ready ]]; then
  ready="$GITHUB_WORKSPACE/.cargo-cache-restore/ready"
fi

if [[ -n $ready ]]; then
  stage="$ready"
  trap 'rm -rf "$stage"; rmdir "$(dirname "$stage")" 2>/dev/null || true' EXIT
elif [[ $1 == unpack && ! -f $archive ]]; then
  if [[ -f target/fingerprints.tar ]]; then
    windows_tar -xf target/fingerprints.tar
    rm target/fingerprints.tar
  fi
  exit 0
elif [[ $1 == unpack ]]; then
  stage=$(mktemp -d ./.cargo-cache.XXXXXXXX)
  trap 'rm -rf "$stage"' EXIT
  if [[ $archive == *.zst ]]; then
    if [[ -n $zstd_bin ]]; then
      if [[ ! -x $native_tar ]] || ! ("$zstd_bin" -T0 -dcq --long=27 "$archive" | drain_after "$native_tar" -xf - -C "$stage"); then
        rm -rf "$stage"
        mkdir -p "$stage"
        "$zstd_bin" -T0 -dcq --long=27 "$archive" | drain_after tar -xf - -C "$stage"
      fi
    else
      windows_tar -xf "$archive" -C "$stage"
    fi
  else
    windows_tar -xf "$archive" -C "$stage"
  fi
  rm "$archive"
  rmdir target 2>/dev/null || true
else
  stage=$(mktemp -d ./.cargo-cache-pack.XXXXXXXX)
  pack_done=false
  moved_srcs=()
  moved_dests=()
  cleanup_pack() {
    if [[ $pack_done != true ]]; then
      rm -f "$archive" "$archive.zst"
      rmdir target 2>/dev/null || true
      local i
      for (( i = ${#moved_srcs[@]} - 1; i >= 0; i-- )); do
        if [[ -d ${moved_srcs[$i]} ]]; then
          restore_dir "${moved_srcs[$i]}" "${moved_dests[$i]}" || true
        fi
      done
    fi
    rm -rf "$stage"
  }
  trap cleanup_pack EXIT
fi

while IFS= read -r path; do
  path=${path%$'\r'}
  case "$path" in
    "") continue ;;
    target) dest=target ;;
    \~/.cargo/registry/index|\~/.cargo/registry/cache|\~/.cargo/git/db)
      path=${path#\~/}
      dest="$HOME/$path" ;;
    *) echo "::error::Unsupported Windows Cargo cache path: $path"; exit 1 ;;
  esac
  if [[ $1 == pack ]]; then
    [[ -d $dest ]] || continue
    mkdir -p "$stage/$(dirname "$path")"
    mv "$dest" "$stage/$path"
    moved_srcs+=("$stage/$path")
    moved_dests+=("$dest")
  elif [[ -d $stage/$path ]]; then
    restore_dir "$stage/$path" "$dest"
  fi
done <<< "$CACHE_PATHS"

if [[ $1 == pack ]]; then
  mkdir -p target
  if [[ ${WINDOWS_CACHE_ZSTD:-true} == true && -n $zstd_bin ]]; then
    if [[ ! -x $native_tar ]] || ! ("$native_tar" --format=pax -cf - -C "$stage" . | "$zstd_bin" -T0 -1 --long=27 -q > "$archive.zst"); then
      tar --format=pax -cf - -C "$stage" . | "$zstd_bin" -T0 -1 --long=27 -q > "$archive.zst"
    fi
  else
    windows_tar --format=pax -cf "$archive" -C "$stage" .
  fi
  pack_done=true
fi
