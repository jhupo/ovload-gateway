"""Enforce Gemini Antigravity CLI outbound identity and v1internal envelope invariants."""

from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[2]
GEMINI_SRC = ROOT / "src/crates/providers/gemini/src"


class GeminiProtocolContractTests(unittest.TestCase):
    def test_antigravity_identity_and_v1internal_endpoints_remain_intact(self):
        config = (GEMINI_SRC / "config.rs").read_text(encoding="utf-8")
        profile = (GEMINI_SRC / "profile.rs").read_text(encoding="utf-8")
        onboarding = (GEMINI_SRC / "credential/onboarding.rs").read_text(encoding="utf-8")
        envelope = (GEMINI_SRC / "transport/envelope.rs").read_text(encoding="utf-8")

        self.assertIn("antigravity/cli/", profile)
        self.assertIn("UA_LINUX_X64", config)
        self.assertIn('"aicode-consumers"', config)
        for os_tag in ("os_type=windows", "os_type=darwin", "os_type=linux"):
            self.assertIn(os_tag, profile)
        self.assertIn("/v1internal:loadCodeAssist", onboarding)
        self.assertIn("/v1internal:onboardUser", onboarding)
        self.assertIn("/v1internal:streamGenerateContent?alt=sse", envelope)
        self.assertIn('"requestType"', envelope)
        self.assertIn('"aicode-consumers"', envelope)


if __name__ == "__main__":
    unittest.main()
