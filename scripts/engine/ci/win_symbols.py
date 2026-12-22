#!/usr/bin/env python3
"""Packs a Windows engine's symbols: chrome.dll.pdb, which the engine's own zip leaves out.

  win_symbols.py --zip <ardia-chromium-win-CPU.zip> --out <out/Release_GN_win_CPU> --dest <dir>

Writes <dest>/<zip name>-symbols.tar.xz and its .sha256. The archive holds chrome.dll.pdb/<ID>/chrome.dll.pdb, the layout
of a symbol store. Refuses a .pdb whose ID isn't the one the zip's chrome.dll names, one with a path that holds a person's
name, and an archive over 100 MB. The engine doesn't wait for its symbols: whatever goes wrong here is a warning with the
reason, also in the run's summary, no archive is left behind, and the exit code stays 0.
"""

import argparse
import hashlib
import mmap
import os
import pathlib
import re
import struct
import tarfile
import uuid
import zipfile

DLL, PDB = "chrome.dll", "chrome.dll.pdb"
MSF = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0"
HOME = re.compile(rb"(?<![\w.-])(?:/Users/|/home/|[A-Za-z]:[\\/]Users[\\/])([^/\\\x00-\x1f]{1,64})", re.IGNORECASE)
BUILD_ACCOUNTS = {b"runner", b"runneradmin"}
LARGEST_ARCHIVE = 100 * 1024 * 1024


class Refused(Exception):
    pass


def dll_id(dll):
    pe = struct.unpack_from("<I", dll, 0x3C)[0]
    if dll[:2] != b"MZ" or dll[pe:pe + 4] != b"PE\0\0":
        raise Refused(f"{DLL} isn't a Windows library")
    count, optional = struct.unpack_from("<H", dll, pe + 6)[0], struct.unpack_from("<H", dll, pe + 20)[0]
    if struct.unpack_from("<H", dll, pe + 24)[0] != 0x20B:
        raise Refused(f"{DLL} isn't a 64-bit library")
    debug, size = struct.unpack_from("<II", dll, pe + 24 + 112 + 6 * 8)
    for index in range(count):
        length, start, raw, offset = struct.unpack_from("<IIII", dll, pe + 24 + optional + 40 * index + 8)
        if start <= debug < start + max(length, raw):
            table = offset + debug - start
            break
    else:
        raise Refused(f"{DLL} names no symbols")
    for entry in range(table, table + size, 28):
        kind, _, _, at = struct.unpack_from("<IIII", dll, entry + 12)
        if kind == 2 and dll[at:at + 4] == b"RSDS":
            return uuid.UUID(bytes_le=bytes(dll[at + 4:at + 20])), struct.unpack_from("<I", dll, at + 20)[0]
    raise Refused(f"{DLL} names no symbols")


def streams(pdb):
    if pdb[:len(MSF)] != MSF:
        raise Refused(f"{PDB} isn't a symbols file")
    block, _, blocks, directory_size, _, directory_map = struct.unpack_from("<6I", pdb, len(MSF))
    if len(pdb) < block * blocks:
        raise Refused(f"{PDB} is cut short")

    def needed(size):
        return 0 if size == 0xFFFFFFFF else -(-size // block)

    def read(numbers, size):
        return b"".join(pdb[number * block:(number + 1) * block] for number in numbers)[:size]

    numbers = struct.unpack_from(f"<{needed(directory_size)}I", pdb, directory_map * block)
    directory = read(numbers, directory_size)
    count = struct.unpack_from("<I", directory)[0]
    sizes = struct.unpack_from(f"<{count}I", directory, 4)
    at = 4 + 4 * count
    for size in sizes:
        numbers = struct.unpack_from(f"<{needed(size)}I", directory, at)
        at += 4 * len(numbers)
        yield read(numbers, 0 if size == 0xFFFFFFFF else size)


def pdb_id(pdb):
    ids = {}
    for index, stream in enumerate(streams(pdb)):
        if index == 1:
            ids["guid"] = uuid.UUID(bytes_le=stream[12:28])
        if index == 3 and len(stream) >= 12:
            return ids["guid"], struct.unpack_from("<I", stream, 8)[0]
    raise Refused(f"{PDB} has no ID")


def refuse_names(pdb):
    for stream in streams(pdb):
        for found in HOME.finditer(stream):
            if found[1].lower() not in BUILD_ACCOUNTS:
                raise Refused(f"{PDB} holds a path from a person's home folder")


def pack(engine_zip, out, dest):
    with zipfile.ZipFile(engine_zip) as packed:
        inside = [name for name in packed.namelist() if name.rsplit("/", 1)[-1] == DLL]
        if len(inside) != 1:
            raise Refused(f"{engine_zip.name} holds {len(inside)} {DLL}")
        guid, age = dll_id(packed.read(inside[0]))
    path = out / PDB
    if not path.is_file() or path.is_symlink():
        raise Refused(f"the build left no {PDB}")
    archive = dest / f"{engine_zip.stem}-symbols.tar.xz"
    with path.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as pdb:
        if pdb_id(pdb) != (guid, age):
            raise Refused(f"{PDB} belongs to another build than {engine_zip.name}")
        refuse_names(pdb)
        info = tarfile.TarInfo(f"{PDB}/{guid.hex.upper()}{age:X}/{PDB}")
        info.size, info.mode = len(pdb), 0o644
        with tarfile.open(archive, "w:xz") as tar:
            tar.addfile(info, pdb)
        size = len(pdb)
    if archive.stat().st_size > LARGEST_ARCHIVE:
        raise Refused(f"the archive would be {archive.stat().st_size >> 20} MB")
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_name(archive.name + ".sha256").write_text(f"{digest}  {archive.name}\n")
    print(f"{archive.name}: {archive.stat().st_size / 1048576:.1f} MB, {size / 1048576:.1f} MB unpacked, ID {guid.hex.upper()}{age:X}")


def warn(engine, reason):
    print(f"::warning title=Windows engine without symbols::{engine} has no symbols: {reason}")
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a") as page:
            page.write(f"**{engine} has no symbols:** {reason}. The engine itself is complete.\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--zip", type=pathlib.Path, required=True)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--dest", type=pathlib.Path, required=True)
    arguments = parser.parse_args()
    try:
        pack(arguments.zip, arguments.out, arguments.dest)
    except Exception as problem:
        for left in arguments.dest.glob(f"{arguments.zip.stem}-symbols.tar.xz*"):
            left.unlink()
        warn(arguments.zip.name, str(problem) if isinstance(problem, Refused) else f"packing them failed ({type(problem).__name__})")


if __name__ == "__main__":
    main()
