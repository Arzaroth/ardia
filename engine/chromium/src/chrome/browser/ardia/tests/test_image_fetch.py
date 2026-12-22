import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

from sanitized_scenarios import build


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


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class ImageFetchTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        built = tempfile.TemporaryDirectory(prefix="ardia-image-fetch-")
        cls.addClassCleanup(built.cleanup)
        stubs = pathlib.Path(built.name, "stubs")
        for name in re.findall(r'#include "([^"]+)"', SOURCE.read_text() + HEADER.read_text()):
            if name != "chrome/browser/ardia/ac_image_fetch.h":
                stub = stubs / name
                stub.parent.mkdir(parents=True, exist_ok=True)
                stub.write_text('#pragma once\n#include "fake_chromium.h"\n')
        case = cls("test_a_closed_tab_makes_no_request")
        cls.program = build(case, built.name, [SOURCE, FAKES / "scenarios.cc"], [stubs, FAKES, ROOT.parents[2]], "-O0")

    def run_group(self, group):
        ran = subprocess.run([str(self.program), group], capture_output=True, text=True, timeout=30)
        self.assertTrue(ran.stdout, ran.stderr)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)

    def test_only_public_addresses_load_and_https_never_becomes_http(self):
        self.run_group("public")

    def test_a_local_page_reaches_its_own_network_and_anything_unexpected_is_public(self):
        self.run_group("page")

    def test_a_page_that_navigated_gets_no_late_image_and_no_further_request(self):
        self.run_group("navigated")

    def test_a_closed_tab_makes_no_request(self):
        self.run_group("closed")

    def test_a_tab_in_another_profile_makes_no_request(self):
        self.run_group("profile")


class ImageFetchWiringTests(unittest.TestCase):
    def test_every_engine_image_request_is_made_by_the_shared_loader(self):
        makers = {path for path in sources()
                  if re.search(r"destination\s*=\s*(?:\w+::)*RequestDestination::kImage", path.read_text())}
        self.assertEqual(makers, {SOURCE, RETIRED_LINUX_LOADER})
        self.assertIn("LocalNetworkAccessRequestPolicy::kBlock", RETIRED_LINUX_LOADER.read_text())

    def test_icon_and_artwork_fetches_use_the_shared_loader(self):
        for path, name in FETCHERS.items():
            text = path.read_text()
            self.assertIn("ardia::ImageLoad load_;", text, str(path))
            self.assertIn(f"base::BindOnce(&{name}::OnLoaded, base::Unretained(fetch))", text, str(path))
            self.assertNotRegex(text, r"SimpleURLLoader::Create|SimpleURLLoader>|ResourceRequest", str(path))

    def test_a_caller_can_name_a_tab_but_never_an_address_space(self):
        rust = REPO / "crates/ardia-engine/src"
        callers = [*FETCHERS, rust / "macos/bridge.mm", rust / "capture.rs", rust / "desktop_ops/images.rs"]
        for path in callers:
            self.assertNotRegex(path.read_text(), r"(?i)ip_?address_?space|client_?security_?state", str(path))

    def test_an_app_and_an_engine_of_different_ages_stay_public_only(self):
        self.assertIn("page_ ? page_->AddressSpaceIn(context) : IPAddressSpace::kPublic;", SOURCE.read_text())
        mac, desktop = FETCHERS
        self.assertRegex((REPO / "engine/ardiacore/src/ardia/core/public/ArdiaCore.h").read_text(),
                         r"- \(void\)fetchIcon:\(NSString\*\)url\s+maxBytes:\(NSUInteger\)maxBytes\s+completion:")
        self.assertRegex(mac.read_text(), r"\[self fetchImage:url\s+maxBytes:maxBytes\s+page:std::nullopt")
        self.assertIn('if (args.contains("key")) {\n      page.emplace(', desktop.read_text())
        bridge = (REPO / "crates/ardia-engine/src/macos/bridge.mm").read_text()
        fetch = bridge[bridge.index('isEqualToString:@"fetchIcon"'):bridge.index("unknown profile request")]
        order = ['if (args[@"tab"] && !tab) {', "finish(nil);", "respondsToSelector:@selector(fetchArtwork:",
                 "[profile fetchArtwork:", "} else {", "[profile fetchIcon:"]
        places = [fetch.index(part) for part in order]
        self.assertEqual(places, sorted(places))


if __name__ == "__main__":
    unittest.main()
