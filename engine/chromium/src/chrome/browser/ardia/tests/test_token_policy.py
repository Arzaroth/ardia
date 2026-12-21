import pathlib
import shutil
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "token_policy"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class TokenPolicyTests(unittest.TestCase):
    def test_a_detached_session_ends_with_every_session_under_it(self):
        sources = [ROOT / name for name in ["ac_cli_token_command.cc", "ac_cli_token_policy.cc", "ac_cli_token_policy_events.cc"]]
        includes = [STUBS, TESTS / "cli_agentic_track_b/stubs", TESTS / "cli_fastpaths", ROOT.parents[2]]
        build_and_run(self, [*sources, STUBS / "scenarios.cc"], includes, "token policy scenarios passed")


if __name__ == "__main__":
    unittest.main()
