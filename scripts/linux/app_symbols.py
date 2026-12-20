#!/usr/bin/env python3
"""usage: scripts/linux/app_symbols.py split LIBRARY OUT_DIR | pack ARCHIVE DEBUG_FILE...

split refuses a LIBRARY linked without a GNU build ID (-Wl,--build-id=sha1),
then writes OUT_DIR/<name>, LIBRARY stripped of its symbol table, and
OUT_DIR/<name>.debug, the symbols objcopy --only-keep-debug kept, so the
<name>+0x... frames of a Linux backtrace can be named. It prints the
stripped path. Needs objcopy (binutils), or the one OBJCOPY names.

pack writes ARCHIVE (.tar.xz) holding each DEBUG_FILE as
.build-id/<xx>/<rest>.debug, the layout of the engine's symbols archive,
which eu-stack --debuginfo-path, gdb and scripts/linux/symbolize.py read,
plus symbols.json naming each file's build ID.
"""
import io
import json
import os
import pathlib
import subprocess
import sys
import tarfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import runtime_files


def split(library, out_dir):
    found = runtime_files.build_id(library)
    if found is None:
        raise ValueError(f'{library} has no GNU build ID, so its backtraces could never be symbolized: link it with -Wl,--build-id=sha1')
    out_dir.mkdir(parents=True, exist_ok=True)
    shipped = out_dir / library.name
    debug = out_dir / f'{library.name}.debug'
    objcopy = os.environ.get('OBJCOPY', 'objcopy')
    subprocess.run([objcopy, '--only-keep-debug', str(library), str(debug)], check=True)
    subprocess.run([objcopy, '--strip-unneeded', f'--add-gnu-debuglink={debug}', str(library), str(shipped)], check=True)
    shipped.chmod(library.stat().st_mode & 0o777)
    if runtime_files.build_id(shipped) != found:
        raise ValueError(f'stripping {library} lost its build ID {found}')
    return shipped


def pack(archive, debug_files):
    kept = []
    partial = archive.with_name(f'.{archive.name}.partial')
    with tarfile.open(partial, 'w:xz') as packed:
        for debug in debug_files:
            found = runtime_files.build_id(debug)
            if found is None:
                raise ValueError(f'{debug} has no GNU build ID, so no backtrace could find it')
            packed.add(debug, arcname=f'.build-id/{found[:2]}/{found[2:]}.debug', filter=_owned_by_root)
            kept.append({'file': debug.name.removesuffix('.debug'), 'build_id': found})
        listing = (json.dumps(sorted(kept, key=lambda entry: entry['file']), indent=2) + '\n').encode()
        info = _owned_by_root(tarfile.TarInfo('symbols.json'))
        info.size = len(listing)
        packed.addfile(info, io.BytesIO(listing))
    os.replace(partial, archive)
    return kept


def _owned_by_root(info):
    info.uid = info.gid = 0
    info.uname = info.gname = ''
    info.mtime = 0
    return info


def main(argv):
    if not argv or argv[0] in ('-h', '--help'):
        print(__doc__.strip())
        return 0 if argv else 64
    try:
        if argv[0] == 'split' and len(argv) == 3:
            print(split(pathlib.Path(argv[1]), pathlib.Path(argv[2])))
            return 0
        if argv[0] == 'pack' and len(argv) >= 3:
            for entry in pack(pathlib.Path(argv[1]), [pathlib.Path(path) for path in argv[2:]]):
                print(f"{entry['build_id']}  {entry['file']}")
            return 0
    except (ValueError, OSError, subprocess.CalledProcessError) as problem:
        print(f'app_symbols.py: {problem}', file=sys.stderr)
        return 1
    print(__doc__.splitlines()[0], file=sys.stderr)
    return 64


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
