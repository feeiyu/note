import unittest
from editor_benchmark_report import correctness_failures, evaluate, percentile


class ReportTest(unittest.TestCase):
    def test_nearest_rank(self):
        self.assertEqual(percentile(range(1, 101), .95), 95)
        self.assertEqual(percentile([7], .99), 7)

    def test_gate_checks_failures_and_slow_tail_not_only_average(self):
        report = {
            "completed": True, "expected_samples": 100, "failures": {},
            "final_bytes": 100, "fixture_bytes": 100,
            "first_visible_ms": 200, "initial_semantic_ms": 400,
            "samples": [
                {"operation": "scroll", "dispatch_ms": 1,
                 "surface_cpu_ms": 2, "dispatch_to_paint_ms": 8,
                 "semantic_errors": 0}
                for _ in range(100)
            ],
        }
        self.assertEqual(evaluate(report)[1], [])
        report["samples"][0]["semantic_errors"] = 1
        self.assertTrue(evaluate(report)[1])
        self.assertTrue(correctness_failures(report))
        report["samples"][0]["semantic_errors"] = 0
        for sample in report["samples"][-6:]:
            sample["surface_cpu_ms"] = 40
        self.assertTrue(evaluate(report)[1])
        self.assertFalse(correctness_failures(report))
        report["completed"] = False
        report["failures"] = {"incorrect_block_geometry_frame": 1}
        report["initial_semantic_ms"] = 20000
        self.assertGreaterEqual(len(evaluate(report)[1]), 4)


if __name__ == "__main__":
    unittest.main()
