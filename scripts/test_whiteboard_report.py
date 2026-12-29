import unittest

from whiteboard_report import summarize


def example():
    def sample(elapsed):
        frame = dict(total_us=8000, build_us=1000, layout_us=2000,
                     prepaint_us=2000, paint_us=3000, other_us=0)
        return dict(operation="drag", elapsed_us=elapsed, dispatch_us=12000,
                    frames=[frame, frame])

    return dict(schema=1, mode="headless-whiteboard-cpu", elements=10_000,
                rounds=2, workload=["drag"], samples=[sample(16700), sample(18000)])


class WhiteboardReport(unittest.TestCase):
    def test_budget_uses_input_elapsed_not_sum_of_overlapping_intervals(self):
        self.assertEqual(list(summarize(example())), [
            ("drag", 2, 1, 16700, 18000, 18000, 18000, 12000, 16000, 4000, 6000)
        ])

    def test_incomplete_or_wrong_scene_is_not_a_fast_result(self):
        for change in [dict(elements=1000), dict(rounds=3), dict(workload=["pan"])]:
            with self.assertRaises(ValueError):
                list(summarize(dict(example(), **change)))
        for frames in [[], [dict(example()["samples"][0]["frames"][0], paint_us=0)]]:
            report = example()
            report["samples"][0]["frames"] = frames
            with self.assertRaises(ValueError):
                list(summarize(report))
