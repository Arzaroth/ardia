import pathlib
import re
import shutil
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
SOURCE = ROOT / "ac_history.cc"
STUBS = TESTS / "history_import"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class HistoryImportTests(unittest.TestCase):
    def test_typed_visits_arrive_once_and_repair_only_earlier_imports(self):
        with tempfile.TemporaryDirectory(prefix="ardia-history-import-") as directory:
            headers = pathlib.Path(directory)
            for name in re.findall(r'^#include "(.+)"$', SOURCE.read_text(), re.M):
                header = headers / name
                header.parent.mkdir(parents=True, exist_ok=True)
                header.write_text('#include "chromium.h"\n')
            includes = [headers, STUBS, TESTS / "cookies_import", ROOT.parents[2]]
            build_and_run(self, [SOURCE, STUBS / "scenarios.cc"], includes, "history import scenarios passed")


if __name__ == "__main__":
    unittest.main()
