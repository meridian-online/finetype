#!/usr/bin/env python3
"""Unit tests for scripts/snapshot_sense_distribution.py."""
from __future__ import annotations

import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
SCRIPT = REPO / "scripts/snapshot_sense_distribution.py"


def make_fake_finetype(bin_path: Path) -> None:
    """Write a stub finetype binary that emits one json-schema per input file."""
    bin_path.write_text(
        "#!/usr/bin/env python3\n"
        "import json, sys\n"
        "from pathlib import Path\n"
        "args = sys.argv[1:]\n"
        "list_file = Path(args[args.index('--files') + 1])\n"
        "out_dir = Path(args[args.index('--out-dir') + 1])\n"
        "paths = [l.strip() for l in list_file.read_text().splitlines() if l.strip()]\n"
        "for i, p in enumerate(paths):\n"
        "    schema = {\n"
        "        'properties': {\n"
        "            'col_a': {'x-finetype-label': 'representation.text.word'},\n"
        "            'col_b': {'x-finetype-label': 'geography.location.country'},\n"
        "        }\n"
        "    }\n"
        "    (out_dir / f'{i:05d}.json').write_text(json.dumps(schema))\n"
    )
    bin_path.chmod(bin_path.stat().st_mode | stat.S_IXUSR)


class SnapshotSenseDistributionTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="test_snapshot_sense_")
        self.root = Path(self.tmp.name)
        self.corpus = self.root / "corpus"
        self.model = self.root / "model"
        self.out = self.root / "out"
        self.model.mkdir()
        self.out.mkdir()
        self.fake_bin = self.root / "fake_finetype"
        make_fake_finetype(self.fake_bin)

        for i in range(10):
            p = self.corpus / f"topic_{i % 2}" / f"table_{i}.parquet"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text("stub")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def run_script(
        self, extra_args: list[str], extra_env: dict[str, str] | None = None
    ) -> subprocess.CompletedProcess[str]:
        env = {
            **os.environ,
            "FINETYPE_BIN": str(self.fake_bin),
            "FINETYPE_MODEL": str(self.model),
        }
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            [sys.executable, str(SCRIPT), *extra_args],
            capture_output=True,
            text=True,
            env=env,
        )

    def test_relative_file_list_via_corpus_root_flag(self) -> None:
        entries = [f"topic_{i % 2}/table_{i}.parquet" for i in range(10)]
        flist = self.root / "rel.files.txt"
        flist.write_text("\n".join(entries) + "\n")

        res = self.run_script([
            "--label", "rel_flag",
            "--file-list", str(flist),
            "--corpus-root", str(self.corpus),
            "--out-dir", str(self.out),
        ])
        self.assertEqual(res.returncode, 0, res.stderr)

        snap = json.loads((self.out / "sense_dist_rel_flag.json").read_text())
        self.assertEqual(snap["files_sampled"], 10)
        self.assertEqual(snap["files_profiled"], 10)
        self.assertEqual(snap["convert_err"], 0)
        self.assertEqual(snap["total_cols"], 20)
        self.assertEqual(snap["label_counts"]["representation.text.word"], 10)
        self.assertEqual(snap["label_counts"]["geography.location.country"], 10)

        # Written companion list keeps relative paths (no local root leaked).
        written = (self.out / "sense_dist_rel_flag.files.txt").read_text().splitlines()
        self.assertEqual(written, entries)

    def test_relative_file_list_via_gittables_dir_env(self) -> None:
        entries = [f"topic_{i % 2}/table_{i}.parquet" for i in range(10)]
        flist = self.root / "rel_env.files.txt"
        flist.write_text("\n".join(entries) + "\n")

        res = self.run_script(
            [
                "--label", "rel_env",
                "--file-list", str(flist),
                "--out-dir", str(self.out),
            ],
            extra_env={"GITTABLES_DIR": str(self.corpus)},
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        snap = json.loads((self.out / "sense_dist_rel_env.json").read_text())
        self.assertEqual(snap["files_profiled"], 10)

    def test_absolute_file_list_still_works(self) -> None:
        entries = [str(self.corpus / f"topic_{i % 2}" / f"table_{i}.parquet") for i in range(10)]
        flist = self.root / "abs.files.txt"
        flist.write_text("\n".join(entries) + "\n")

        res = self.run_script([
            "--label", "abs_list",
            "--file-list", str(flist),
            "--corpus-root", str(self.root / "unused_root"),
            "--out-dir", str(self.out),
        ])
        self.assertEqual(res.returncode, 0, res.stderr)
        snap = json.loads((self.out / "sense_dist_abs_list.json").read_text())
        self.assertEqual(snap["files_profiled"], 10)

    def test_refuses_list_with_more_than_ten_percent_missing(self) -> None:
        entries = [f"topic_{i % 2}/table_{i}.parquet" for i in range(8)] + [
            "topic_0/missing_1.parquet",
            "topic_1/missing_2.parquet",
        ]
        flist = self.root / "missing.files.txt"
        flist.write_text("\n".join(entries) + "\n")

        stale = self.out / "sense_dist_missing_case.json"
        stale.write_text('{"stale": true}')

        res = self.run_script([
            "--label", "missing_case",
            "--file-list", str(flist),
            "--corpus-root", str(self.corpus),
            "--out-dir", str(self.out),
        ])
        self.assertEqual(res.returncode, 4)
        self.assertFalse(stale.exists(), "stale snapshot must be removed on exit 4")

    def test_allow_missing_overrides_missing_guard(self) -> None:
        entries = [f"topic_{i % 2}/table_{i}.parquet" for i in range(8)] + [
            "topic_0/missing_1.parquet",
            "topic_1/missing_2.parquet",
        ]
        flist = self.root / "missing_ok.files.txt"
        flist.write_text("\n".join(entries) + "\n")

        res = self.run_script([
            "--label", "missing_ok",
            "--file-list", str(flist),
            "--corpus-root", str(self.corpus),
            "--out-dir", str(self.out),
            "--allow-missing",
        ])
        self.assertEqual(res.returncode, 0, res.stderr)
        snap = json.loads((self.out / "sense_dist_missing_ok.json").read_text())
        self.assertEqual(snap["files_profiled"], 8)
        self.assertEqual(snap["convert_err"], 2)

    def test_refuses_empty_file_list(self) -> None:
        flist = self.root / "empty.files.txt"
        flist.write_text("\n")

        res = self.run_script([
            "--label", "empty_case",
            "--file-list", str(flist),
            "--corpus-root", str(self.corpus),
            "--out-dir", str(self.out),
        ])
        self.assertEqual(res.returncode, 4)


if __name__ == "__main__":
    unittest.main()
