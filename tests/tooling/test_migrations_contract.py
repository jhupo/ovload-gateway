"""Enforce SQL migration naming, monotonic numbering, and byte-level immutability."""

import hashlib
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[2]
MIGRATIONS = ROOT / "src/migrations"
CHECKSUM_MANIFESTS = (MIGRATIONS / ".frozen-sha256", MIGRATIONS / ".forward-sha256")
FILENAME_RE = re.compile(r"^(\d{4})_([a-z0-9]+(?:_[a-z0-9]+)*)\.sql$")
TBL_PREFIX_RE = re.compile(r"(?i)\bcreate\s+table\s+(?:if\s+not\s+exists\s+)?(?:[a-z0-9_]+\.)?tbl_")


def lf_sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


class MigrationsContractTests(unittest.TestCase):
    def test_migration_filenames_are_strictly_increasing_snake_case_without_tbl_prefix(self):
        sql_files = sorted(p for p in MIGRATIONS.glob("*.sql"))
        self.assertGreaterEqual(len(sql_files), 1)
        seen_numbers = []
        for path in sql_files:
            match = FILENAME_RE.fullmatch(path.name)
            self.assertIsNotNone(match, f"Invalid migration filename: {path.name}")
            number = int(match.group(1))
            seen_numbers.append((number, path.name))
            text = path.read_text(encoding="utf-8")
            self.assertIsNone(
                TBL_PREFIX_RE.search(text),
                f"Do not use tbl_ prefix in {path.name}",
            )

        for (prev_num, prev_name), (curr_num, curr_name) in zip(seen_numbers, seen_numbers[1:]):
            self.assertLess(
                prev_num,
                curr_num,
                f"Duplicate or out-of-order migration number: {prev_name} vs {curr_name}",
            )

    def test_all_migrations_are_registered_and_match_frozen_sha256(self):
        entries = {}
        for manifest in CHECKSUM_MANIFESTS:
            self.assertTrue(manifest.is_file(), f"Missing migration manifest: {manifest.name}")
            for raw_line in manifest.read_text(encoding="utf-8").splitlines():
                line = raw_line.strip()
                if not line:
                    continue
                digest, name = line.split(None, 1)
                name = name.lstrip("*")
                self.assertNotIn(name, entries, f"Duplicate migration checksum: {name}")
                entries[name] = digest.lower()

        sql_names = {p.name for p in MIGRATIONS.glob("*.sql")}
        self.assertEqual(
            set(entries.keys()),
            sql_names,
            "Every SQL migration must be registered in a checksum manifest",
        )
        for name, expected in sorted(entries.items()):
            actual = lf_sha256(MIGRATIONS / name)
            self.assertEqual(
                actual,
                expected,
                f"Frozen SQL migration modified: {name} (append a new migration instead)",
            )


if __name__ == "__main__":
    unittest.main()
