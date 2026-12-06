"""Enforce frontend i18n synchronization, single root Toaster, and module boundaries."""

import json
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[2]
WEB_SRC = ROOT / "web/src"
LOCALES = WEB_SRC / "i18n/locales"
PLURAL_SUFFIX_RE = re.compile(r"_(one|other)$")
ECHARTS_IMPORT_RE = re.compile(r"""from\s+['"]echarts(?:/|['"])""")


def collect_leaves(node, prefix=""):
    leaves = {}
    for key, value in node.items():
        path = f"{prefix}.{key}" if prefix else key
        if isinstance(value, dict):
            leaves.update(collect_leaves(value, path))
        else:
            leaves[path] = value
    return leaves


class FrontendContractsTests(unittest.TestCase):
    def test_en_and_zh_locale_pairs_are_valid_non_empty_and_key_synchronized(self):
        en_files = sorted(LOCALES.glob("en*.json"))
        self.assertGreaterEqual(len(en_files), 6)
        for en_path in en_files:
            zh_path = LOCALES / en_path.name.replace("en", "zh", 1)
            self.assertTrue(zh_path.is_file(), f"Missing Chinese locale pair for {en_path.name}")

            en_leaves = collect_leaves(json.loads(en_path.read_text(encoding="utf-8")))
            zh_leaves = collect_leaves(json.loads(zh_path.read_text(encoding="utf-8")))

            for locale_name, leaves in ((en_path.name, en_leaves), (zh_path.name, zh_leaves)):
                for key, val in leaves.items():
                    if isinstance(val, list):
                        self.assertTrue(val, f"{locale_name}:{key} list must not be empty")
                        for item in val:
                            self.assertIsInstance(item, str, f"{locale_name}:{key} items must be strings")
                            self.assertTrue(item.strip(), f"{locale_name}:{key} items must not be empty")
                    else:
                        self.assertIsInstance(val, str, f"{locale_name}:{key} must be a string")
                        self.assertTrue(val.strip(), f"{locale_name}:{key} must not be empty")

            en_base = {PLURAL_SUFFIX_RE.sub("", k) for k in en_leaves}
            zh_base = {PLURAL_SUFFIX_RE.sub("", k) for k in zh_leaves}
            self.assertEqual(
                en_base,
                zh_base,
                f"Locale key mismatch between {en_path.name} and {zh_path.name}: "
                f"en_only={sorted(en_base - zh_base)}, zh_only={sorted(zh_base - en_base)}",
            )

    def test_single_root_sonner_toaster(self):
        toaster_mounts = [
            p.relative_to(ROOT).as_posix()
            for p in WEB_SRC.rglob("*.tsx")
            if not p.name.endswith(".test.tsx") and "<Toaster" in p.read_text(encoding="utf-8")
        ]
        self.assertEqual(toaster_mounts, ["web/src/routes/__root.tsx"])

    def test_production_modules_respect_echarts_test_utils_and_api_boundaries(self):
        allowed_echarts = {
            "web/src/components/telemetry-chart.tsx",
            "web/src/components/telemetry-chart-runtime.ts",
        }
        for path in WEB_SRC.rglob("*"):
            if path.suffix not in {".ts", ".tsx"} or path.name.endswith((".test.ts", ".test.tsx")):
                continue
            rel = path.relative_to(ROOT).as_posix()
            text = path.read_text(encoding="utf-8")
            if "test-utils" not in path.parts:
                self.assertNotIn("test-utils", text, f"Production module imports test-utils: {rel}")
            if ECHARTS_IMPORT_RE.search(text):
                self.assertIn(
                    rel,
                    allowed_echarts,
                    f"Use TelemetryChart instead of importing echarts directly in {rel}",
                )


if __name__ == "__main__":
    unittest.main()
