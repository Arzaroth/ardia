import pathlib
import re
import shutil
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
FAKES = TESTS / "passwords_update"
REPO = ROOT.parents[5]
LINUX = REPO / "engine/ardiacore-linux/src"
ENGINE = [ROOT / f"{name}.cc" for name in ("ac_engine", "ac_passwords", "ac_passwords_entries", "ac_sensitive_args")]
HEADERS = [ROOT / f"{name}.h" for name in ("ac_engine", "ac_known_args", "ac_passwords_internal", "ac_sensitive_args")]
VALUES = TESTS / "cli_fastpaths"
KNOWN = {
    "ac_passwords.cc": {
        "ac_passwords_add": (["origin", "username"], ["password"]),
        "ac_passwords_update": (["origin", "username", "newUsername"], ["newPassword"]),
    },
    "ac_passwords_page.cc": {"ac_passwords_page_update": (["url", "username"], ["password"])},
    "ac_autofill_edit.cc": {
        "ac_autofill_save_address": (["address"], []),
        "ac_autofill_save_card": (["card"], ["number"]),
    },
}


class PasswordsUpdateTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_an_edit_changes_the_login_or_is_an_error(self):
        with tempfile.TemporaryDirectory(prefix="ardia-passwords-update-") as directory:
            stubs = pathlib.Path(directory, "stubs")
            text = "\n".join(path.read_text() for path in [*ENGINE, *HEADERS])
            for name in set(re.findall(r'#include "([^"]+)"', text)):
                real = name == "chrome/browser/ardia/public/ac_engine.h" or ROOT / pathlib.Path(name).name in HEADERS
                if real or name in ("base/values.h", "base/strings/string_util.h", "base/strings/strcat.h") or name.startswith("base/json/"):
                    continue
                stub = stubs / name
                stub.parent.mkdir(parents=True, exist_ok=True)
                stub.write_text('#pragma once\n#include "fake_chromium.h"\n')
            sources = [*ENGINE, LINUX / "ardia/linux/ac_linux_credentials.cc", FAKES / "scenarios.cc"]
            build_and_run(self, sources, [stubs, FAKES, ROOT.parents[2], LINUX, VALUES], "passwords update scenarios passed", directory)

    def test_every_call_that_saves_a_login_card_or_address_refuses_unknown_names_first(self):
        for file, calls in KNOWN.items():
            text = (ROOT / file).read_text()
            for call, (names, secrets) in calls.items():
                body = text[re.search(rf"^AC_PROFILE_CALL\({call}\b", text, re.M).end():]
                check = re.search(r"HasOnly\(call\.args\(\),\s*\{([^}]*)\}(?:,\s*\{([^}]*)\})?\)", body)
                self.assertEqual(re.findall(r'"([^"]+)"', check.group(1)), names, call)
                self.assertEqual(re.findall(r'"([^"]+)"', check.group(2) or ""), secrets, call)
                self.assertNotRegex(body[:check.start()], r"Open\(|SecretAt\(|Load\(|ReadPage\(|^AC_PROFILE_CALL", call)
        edit = (ROOT / "ac_autofill_edit.cc").read_text()
        self.assertIn('HasOnly(*card, {"id", "name", "expMonth", "expYear"})', edit)
        self.assertRegex(edit, r'names = \{"id"\};\s*for \(const auto& \[name, type\] : ardia::autofill_internal::kAddressFields\)')
        self.assertIn("HasOnly(*address, names)", edit)

    def test_the_hosts_send_only_names_the_engine_knows(self):
        nested = {"ac_autofill_save_card": {"id", "name", "expMonth", "expYear"}}
        fields = re.search(r"kAddressFields\[\] =\s*\{(.*?)\n\};", (ROOT / "ac_autofill_internal.h").read_text(), re.S)
        host = (REPO / "engine/ardiacore-linux/src/ardia/linux/ac_linux_credentials.cc").read_text()
        host_fields = re.search(r"kAddressFields\[\]\s*=\s*\{(.*?)\};", host, re.S)
        self.assertEqual(re.findall(r'"(\w+)"', host_fields.group(1)), re.findall(r'\{"(\w+)",', fields.group(1)))
        sent = (REPO / "engine/ardiacore-linux/tests/fixtures/credentials_scenarios.cc").read_text()
        for calls in KNOWN.values():
            for call, (names, secrets) in calls.items():
                if call in ("ac_passwords_page_update", "ac_autofill_save_address"):
                    continue
                known = {*names, *secrets, *(f"{name}Hex" for name in secrets), *nested.get(call, ())}
                texts = re.findall(rf'"{call}",\s*(?:std::string\()?R"\((.*?)\)"', sent, re.S)
                self.assertTrue(texts, call)
                for text in texts:
                    self.assertLessEqual(set(re.findall(r'"(\w+)":', text)), known, call)
        shared = (REPO / "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_engine_api.cc").read_text()
        body = shared[shared.index("void RunEngineServiceCall("):]
        self.assertEqual(re.findall(r'Set\("(\w+)"', body), ["offTheRecord"])


if __name__ == "__main__":
    unittest.main()
