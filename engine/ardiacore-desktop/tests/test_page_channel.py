import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

TESTS = pathlib.Path(__file__).resolve().parent
SOURCE = TESTS.parent / 'src'
CHANNEL = SOURCE / 'ardia/desktop/ac_desktop_page_channel.cc'


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class PageChannelTests(unittest.TestCase):
    def build(self, channel_text):
        with tempfile.TemporaryDirectory(prefix='ardia-page-channel-') as scratch:
            root = pathlib.Path(scratch)
            channel = root / 'channel.cc'
            channel.write_text(channel_text)
            for text in (channel_text, CHANNEL.with_suffix('.h').read_text()):
                for include in re.findall(r'#include "([^"]+)"', text):
                    if include.startswith('ardia/desktop/ac_desktop_page_'):
                        continue
                    stub = root / 'stubs' / include
                    stub.parent.mkdir(parents=True, exist_ok=True)
                    stub.write_text(f'#include "{TESTS / "page_channel_stubs.h"}"\n')
            binary = root / 'page_channel_test'
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-O1', '-Wall', '-Wextra', '-Werror',
                            '-Wno-unused-parameter', '-fsanitize=address,undefined', '-I', str(root / 'stubs'),
                            '-I', str(SOURCE), str(channel), str(TESTS / 'page_channel_test.cc'), '-o', str(binary)],
                           check=True, timeout=120)
            return subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)

    def test_the_channel_holds_its_boundary_in_every_reachable_state(self):
        result = self.build(CHANNEL.read_text())
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('lifecycle:', result.stdout)
        print(result.stdout.strip())


if __name__ == '__main__':
    unittest.main()
