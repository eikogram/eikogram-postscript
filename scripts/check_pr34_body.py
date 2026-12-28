"""Run with safe-run python scripts/check_pr34_body.py from the repo root."""

import json
from pathlib import Path
import subprocess
import unittest


BODY = Path("tmp/scratch/pr34_body.md")
FILES = {".github/workflows/artifacts.yml", "README.adoc", "RELEASING.adoc"}


class PullRequest34(unittest.TestCase):
    def test_body_file(self):
        self.assertTrue(BODY.is_file(), f"Missing {BODY}")
        body = BODY.read_text(encoding="utf-8")
        self.assertIn("changes only", body)
        self.assertIn("not a release", body)
        self.assertIn("(`.github/workflows/release.yml`) is unchanged", body)
        self.assertEqual(
            {line.split("`")[1] for line in body.splitlines() if line.startswith("- `")},
            FILES,
        )

    def test_published_body(self):
        pr = json.loads(subprocess.check_output([
            "gh", "pr", "view", "34", "--repo", "eikogram/postscript-rs",
            "--json", "body,files",
        ]))
        self.assertEqual({file["path"] for file in pr["files"]}, FILES)
        self.assertNotIn("Add .github/workflows/release.yml", pr["body"])
        self.assertEqual(pr["body"].strip(), BODY.read_text(encoding="utf-8").strip())


if __name__ == "__main__":
    unittest.main()
