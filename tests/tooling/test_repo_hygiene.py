"""Enforce repository hygiene, markdown link validity, secret/legacy bans, and import-safe deploy tests."""

import ast
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[2]
SKIP_DIRS = {".git", "node_modules", "target", "dist", ".runtime", "__pycache__"}
MD_LINK_RE = re.compile(r"\[[^\]]+\]\(([^)#\s]+)")
PRIVATE_KEY_RE = re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----")
FORBIDDEN_CALL_ROOTS = {"subprocess", "socket", "paramiko", "urlopen"}


class RepoHygieneTests(unittest.TestCase):
    def test_markdown_relative_links_resolve_to_existing_files(self):
        broken = []
        for md in sorted(ROOT.rglob("*.md")):
            if any(part in SKIP_DIRS for part in md.parts):
                continue
            text = md.read_text(encoding="utf-8", errors="replace")
            # Strip fenced code blocks before scanning links
            stripped = re.sub(r"```.*?```", "", text, flags=re.S)
            for match in MD_LINK_RE.finditer(stripped):
                target = match.group(1)
                if target.startswith(("http://", "https://", "mailto:", "conversation://", "file://")):
                    continue
                resolved = (md.parent / target).resolve()
                if not resolved.exists():
                    broken.append(f"{md.relative_to(ROOT).as_posix()} -> {target}")
        self.assertEqual(broken, [], f"Broken markdown links found: {broken}")

    def test_deploy_and_workflows_exclude_legacy_targets_and_runtime_state(self):
        dockerignore = (ROOT / "deploy/Dockerfile.dockerignore").read_text(encoding="utf-8")
        self.assertIn("**/.runtime", dockerignore)

        active_files = [
            *sorted((ROOT / "deploy").glob("compose*.yml")),
            *sorted((ROOT / "deploy").glob("Dockerfile*")),
            ROOT / "deploy/config.example.yaml",
            ROOT / "deploy/.env.example",
            *sorted((ROOT / ".github/workflows").glob("*.yml")),
        ]
        for path in active_files:
            if not path.is_file():
                continue
            rel = path.relative_to(ROOT).as_posix()
            text = path.read_text(encoding="utf-8", errors="ignore")
            self.assertNotIn("192.168.2.150", text, f"Legacy server IP in {rel}")
            self.assertNotIn("/readyz", text, f"Superseded /readyz endpoint in {rel}")
            self.assertNotIn("api-blue", text, f"Superseded blue/green service in {rel}")
            self.assertNotIn("api-green", text, f"Superseded blue/green service in {rel}")
            self.assertIsNone(PRIVATE_KEY_RE.search(text), f"Private key material in {rel}")

    def test_deploy_test_modules_have_no_top_level_network_or_subprocess_calls_on_import(self):
        for path in sorted((ROOT / "tests/deploy").glob("*.py")):
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=path.name)
            for stmt in tree.body:
                if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                    continue
                if isinstance(stmt, ast.If):
                    # Allow `if __name__ == "__main__":`
                    test_src = ast.unparse(stmt.test) if hasattr(ast, "unparse") else ""
                    if "__name__" in test_src:
                        continue
                for node in ast.walk(stmt):
                    if isinstance(node, ast.Call):
                        func = node.func
                        root_name = (
                            func.id
                            if isinstance(func, ast.Name)
                            else func.value.id
                            if isinstance(func, ast.Attribute) and isinstance(func.value, ast.Name)
                            else None
                        )
                        self.assertNotIn(
                            root_name,
                            FORBIDDEN_CALL_ROOTS,
                            f"{path.name} executes {root_name} at import time",
                        )

    def test_no_nested_web_github_templates(self) -> None:
        self.assertFalse(
            (ROOT / "web/.github").exists(),
            "Nested web/.github templates are ignored by GitHub and must not exist",
        )


if __name__ == "__main__":
    unittest.main()
