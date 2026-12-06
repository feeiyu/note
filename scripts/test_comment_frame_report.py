import unittest

from comment_frame_report import summarize


def report():
    def frame(n):
        return dict(total_us=n, build_us=n, layout_us=0, prepaint_us=0, paint_us=0, other_us=0)
    return {
        "schema": 2, "mode": "headless-workspace-cpu",
        "workload": [dict(name="move", group="caret", count=2), dict(name="type", group="edit", count=1)],
        "samples": [dict(operation=op, input_frames=[frame(1000), frame(3000)],
                         followup_frames=[frame(9000)] if op == "type" else [])
                    for op in ("move", "move", "type")],
    }


class CommentFrames(unittest.TestCase):
    def test_quantiles_are_per_draw_and_followup_is_separate(self):
        groups = {name: values for name, *values in summarize(report())}
        self.assertEqual(groups["caret"][:4], ["4", "1.00", "3.00", "2.00"])
        self.assertEqual(groups["followup"][:4], ["1", "9.00", "9.00", "9.00"])

    def test_rejects_missing_draws_and_unaccounted_time(self):
        result = report()
        result["samples"][0]["input_frames"][0]["total_us"] += 1
        with self.assertRaises(ValueError):
            list(summarize(result))
        result["samples"].pop(0)
        with self.assertRaises(ValueError):
            list(summarize(result))
        result = report()
        result["samples"][0]["input_frames"].clear()
        with self.assertRaises(ValueError):
            list(summarize(result))

    def test_legacy_report_uses_the_original_definitions(self):
        result = report()
        sample = result["samples"][0]
        result.update(schema=1, pairs=1, samples=[
            dict(sample, operation=name) for name in ("right", "left", "scroll_down", "scroll_up", "x", "backspace")
        ])
        del result["workload"]
        self.assertEqual([row[0] for row in summarize(result)], ["caret", "scroll", "edit"])
