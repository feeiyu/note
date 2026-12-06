import contextlib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest

from editor_benchmark_fixture import blocks, generate


class FixtureTest(unittest.TestCase):
    def test_deterministic_complete_blocks_and_independent_oracle(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "first.md"
            second = Path(directory) / "second.md"
            with contextlib.redirect_stdout(io.StringIO()):
                generate(first, 1)
                generate(second, 1)
            data = first.read_bytes()
            self.assertEqual(data, second.read_bytes())
            manifest = json.loads(first.with_suffix(".md.json").read_text())
            self.assertEqual(manifest["bytes"], len(data))
            self.assertGreaterEqual(len(data), 1024 * 1024)
            self.assertEqual(manifest["sha256"], hashlib.sha256(data).hexdigest())
            self.assertEqual(manifest["lines"], data.count(b"\n") + 1)
            lines = data.decode().splitlines()
            previous_end = 0
            for region in manifest["regions"]:
                start, end = region["start"], region["end"]
                self.assertGreaterEqual(start, previous_end)
                self.assertEqual(lines[end], "")
                if region["kind"] == "code":
                    self.assertTrue(lines[start].startswith("```"))
                    self.assertEqual(lines[end - 1], "```")
                if region["kind"] == "table":
                    self.assertTrue(all(line.startswith("|") for line in lines[start:end]))
                previous_end = end
            self.assertEqual({p["kind"] for p in manifest["probes"]},
                             {"code", "list", "table", "prose", "boundaries"})
            with self.assertRaises(FileExistsError):
                generate(first, 1)

    def test_rejects_nonpositive_size(self):
        with self.assertRaises(ValueError):
            generate(Path("unused.md"), 0)

    def test_wide_unique_cells_preserve_shape(self):
        _, table = list(blocks(64, unique_cells=True))[2]
        lines = table.splitlines()
        self.assertEqual(len(lines), 6002)
        self.assertEqual(len(set(lines[2:])), 6000)
        self.assertTrue(all(line.count("|") == 65 for line in lines))


if __name__ == "__main__":
    unittest.main()
