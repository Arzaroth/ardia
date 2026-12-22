import hashlib
import os
import pathlib
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import uuid
import zipfile

CI = pathlib.Path(__file__).resolve().parents[1]
GUID = uuid.UUID("08400963-ea12-c906-4c4c-44205044422e")
BLOCK = 512


def dll(guid=GUID, age=1, symbols=True):
    pe, optional, start, offset = 0x80, 240, 0x1000, 0x400
    image = bytearray(0x600)
    image[:2] = b"MZ"
    struct.pack_into("<I", image, 0x3C, pe)
    image[pe:pe + 4] = b"PE\0\0"
    struct.pack_into("<HH", image, pe + 4, 0xAA64, 1)
    struct.pack_into("<H", image, pe + 20, optional)
    struct.pack_into("<H", image, pe + 24, 0x20B)
    if symbols:
        struct.pack_into("<II", image, pe + 24 + 112 + 48, start, 28)
    struct.pack_into("<IIII", image, pe + 24 + optional + 8, 0x200, start, 0x200, offset)
    record = b"RSDS" + guid.bytes_le + struct.pack("<I", age) + b"chrome.dll.pdb\0"
    struct.pack_into("<IIII", image, offset + 12, 2, len(record), start + 0x40, offset + 0x40)
    image[offset + 0x40:offset + 0x40 + len(record)] = record
    return bytes(image)


def pdb(guid=GUID, age=1, names=b"public names", missing_stream=False):
    info = struct.pack("<III", 20000404, 0, 1) + guid.bytes_le
    dbi = struct.pack("<iII", -1, 19990903, age)
    streams = [b"", info, b"", dbi, names] + ([None] if missing_stream else [])
    blocks, placed = [b"", b"", b""], []

    def place(data):
        numbers = []
        for at in range(0, len(data), BLOCK):
            blocks.append(b"\xEE" * BLOCK)
            numbers.append(len(blocks))
            blocks.append(data[at:at + BLOCK].ljust(BLOCK, b"\0"))
        return [number for number in numbers]

    for data in streams:
        placed.append(place(data) if data else [])
    sizes = [0xFFFFFFFF if data is None else len(data) for data in streams]
    directory = struct.pack(f"<{1 + len(sizes)}I", len(sizes), *sizes)
    directory += b"".join(struct.pack(f"<{len(numbers)}I", *numbers) for numbers in placed)
    held = place(directory)
    blocks.append(struct.pack(f"<{len(held)}I", *held).ljust(BLOCK, b"\0"))
    header = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0" + struct.pack("<6I", BLOCK, 1, len(blocks), len(directory), 0, len(blocks) - 1)
    blocks[0], blocks[1], blocks[2] = header.ljust(BLOCK, b"\0"), bytes(BLOCK), bytes(BLOCK)
    return b"".join(blocks)


class WindowsSymbolsTests(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory()
        self.addCleanup(held.cleanup)
        self.tmp = pathlib.Path(held.name)

    def pack(self, library, symbols):
        zipped = self.tmp / "ardia-chromium-win-arm64.zip"
        with zipfile.ZipFile(zipped, "w") as archive:
            archive.writestr("chrome-win/chrome.dll", library)
        if symbols is not None:
            (self.tmp / "chrome.dll.pdb").write_bytes(symbols)
        return subprocess.run([sys.executable, "-I", CI / "win_symbols.py", "--zip", zipped, "--out", self.tmp, "--dest", self.tmp],
                              capture_output=True, text=True, env=dict(os.environ, GITHUB_STEP_SUMMARY=str(self.tmp / "summary")))

    def refused(self, library, symbols, why):
        (self.tmp / "summary").unlink(missing_ok=True)
        done = self.pack(library, symbols)
        self.assertEqual(done.returncode, 0, "the engine doesn't wait for its symbols")
        summary = (self.tmp / "summary").read_text()
        self.assertIn(why, summary)
        self.assertIn("::warning title=Windows engine without symbols::ardia-chromium-win-arm64.zip has no symbols: ", done.stdout)
        self.assertIn(why, done.stdout)
        self.assertEqual(list(self.tmp.glob("*-symbols.tar.xz*")), [])
        return done.stdout + done.stderr + summary

    def test_the_archive_holds_the_file_under_its_id(self):
        symbols = pdb(names=b"names " * 700, missing_stream=True)
        done = self.pack(dll(), symbols)
        self.assertEqual((done.returncode, "::warning" in done.stdout), (0, False), done.stdout)
        self.assertFalse((self.tmp / "summary").exists())
        archive = self.tmp / "ardia-chromium-win-arm64-symbols.tar.xz"
        with tarfile.open(archive) as tar:
            member, = tar.getmembers()
            self.assertEqual(member.name, "chrome.dll.pdb/08400963EA12C9064C4C44205044422E1/chrome.dll.pdb")
            self.assertEqual((member.uname, member.gname, member.uid, member.mtime), ("", "", 0, 0))
            self.assertEqual(tar.extractfile(member).read(), symbols)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.assertEqual(archive.with_name(archive.name + ".sha256").read_text(), f"{digest}  {archive.name}\n")

    def test_symbols_of_another_build_are_refused(self):
        self.refused(dll(), pdb(guid=uuid.uuid4()), "another build")
        self.refused(dll(), pdb(age=2), "another build")

    def test_a_persons_name_is_refused_and_not_printed(self):
        for path in (b"/Users/alexandra/src/a.obj", b"/home/alexandra/a", b"C:\\Users\\alexandra\\a", b"c:/users/alexandra/a"):
            with self.subTest(path):
                self.assertNotIn("alexandra", self.refused(dll(), pdb(names=b"x\0" + path), "home folder"))
        split = b"y" * (BLOCK - 9) + b"\0/home/alexandra/a"
        self.refused(dll(), pdb(names=split), "home folder")

    def test_the_build_machines_own_account_is_fine(self):
        self.assertNotIn("::warning", self.pack(dll(), pdb(names=b"\0/home/runner/work/a\0C:\\Users\\runneradmin\\a\0src/home/page.cc")).stdout)

    def test_a_missing_or_broken_file_is_refused(self):
        self.refused(dll(), None, "left no")
        self.refused(dll(), b"not symbols", "isn't a symbols file")
        self.refused(dll(), pdb()[:-BLOCK], "cut short")
        self.refused(dll(symbols=False), pdb(), "names no symbols")
        self.refused(dll()[:0x90], pdb(), "packing them failed")

    def test_packing_and_publishing_both_use_it(self):
        tree = (CI / "tree.sh").read_text()
        self.assertIn('ci/win_symbols.py" --zip "$dest/ardia-chromium-win-$WIN_CPU.zip"', tree)

    def test_an_engine_is_published_with_or_without_its_symbols(self):
        source = (CI / "publish.sh").read_text()
        block = source[source.index("    uploads=("):source.index("    row=$(printf")]
        zipped, symbols = "ardia-chromium-win-arm64.zip", "ardia-chromium-win-arm64-symbols.tar.xz"
        (self.tmp / zipped).write_text("engine")
        script = ('set -euo pipefail\ngh() { echo "gh $*"; }\ntag_has_key() { :; }\nrepo=. key=k tag=t gh_repo=o/r\n'
                  f'dest={self.tmp} asset={zipped} symbols={symbols}\nzip=$dest/$asset\ncompanions=("$asset.sha256")\n'
                  + block + '\necho "companions ${companions[*]}" >&2\n')
        env = dict(os.environ, GITHUB_STEP_SUMMARY=str(self.tmp / "summary"))
        for there in (False, True):
            if there:
                (self.tmp / symbols).write_text("symbols")
                (self.tmp / f"{symbols}.sha256").write_text("sum")
                (self.tmp / "summary").unlink()
            with self.subTest(symbols=there):
                done = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env)
                self.assertEqual(done.returncode, 0, done.stderr)
                upload, = (line for line in done.stderr.splitlines() if line.startswith("gh release upload"))
                self.assertIn(f"/{zipped} ", upload)
                self.assertEqual(symbols in upload, there)
                self.assertEqual(f"companions {zipped}.sha256 {symbols} {symbols}.sha256" in done.stderr, there)
                self.assertEqual("::warning title=Windows engine without symbols::" in done.stderr, not there)
                self.assertEqual((self.tmp / "summary").exists(), not there)
                self.assertNotIn("::warning", done.stdout)


if __name__ == "__main__":
    unittest.main()
