import pathlib
import re
import shutil
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
REPO = ROOT.parents[5]
FAKES = TESTS / "image_fetch"
SOURCE = ROOT / "ac_image_fetch.cc"
HEADER = ROOT / "ac_image_fetch.h"
RETIRED_LINUX_LOADER = REPO / "engine/ardiacore-linux/src/ardia/linux/ac_linux_favicons.cc"
FETCHERS = {
    REPO / "engine/ardiacore/src/ardia/core/ac_icon_fetch.mm": "IconFetch",
    REPO / "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_profile_ops.cc": "DesktopIconFetch",
}
LAYERS = ("engine/ardiacore/src", "engine/ardiacore-desktop/src", "engine/ardiacore-linux/src",
          "engine/chromium/src/chrome/browser/ardia", "scripts/windows/engine/src")


def sources():
    for layer in LAYERS:
        for path in sorted((REPO / layer).rglob("*")):
            if path.suffix in (".cc", ".mm", ".h") and TESTS not in path.parents:
                yield path


class ImageFetchTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_only_public_addresses_load_and_https_never_becomes_http(self):
        with tempfile.TemporaryDirectory(prefix="ardia-image-fetch-") as directory:
            stubs = pathlib.Path(directory, "stubs")
            for name in re.findall(r'#include "([^"]+)"', SOURCE.read_text() + HEADER.read_text()):
                if name != "chrome/browser/ardia/ac_image_fetch.h":
                    stub = stubs / name
                    stub.parent.mkdir(parents=True, exist_ok=True)
                    stub.write_text('#pragma once\n#include "fake_chromium.h"\n')
            build_and_run(self, [SOURCE, FAKES / "scenarios.cc"], [stubs, FAKES, ROOT.parents[2]],
                          "image fetch scenarios passed", directory)

    def test_every_engine_image_request_is_made_by_the_shared_loader(self):
        makers = {path for path in sources()
                  if re.search(r"destination\s*=\s*(?:\w+::)*RequestDestination::kImage", path.read_text())}
        self.assertEqual(makers, {SOURCE, RETIRED_LINUX_LOADER})
        self.assertIn("LocalNetworkAccessRequestPolicy::kBlock", RETIRED_LINUX_LOADER.read_text())

    def test_icon_and_artwork_fetches_use_the_shared_loader(self):
        for path, name in FETCHERS.items():
            text = path.read_text()
            self.assertIn("loader_ = ardia::CreatePublicImageLoader(", text, str(path))
            self.assertIn(f"&{name}::OnRedirectRefused", text, str(path))
            self.assertNotRegex(text, r"SimpleURLLoader::Create|ResourceRequest", str(path))


if __name__ == "__main__":
    unittest.main()
