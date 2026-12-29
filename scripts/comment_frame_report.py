"""Summarize per-frame CPU timings from the comment_frames benchmark."""
import argparse
import json
from collections import defaultdict
from pathlib import Path
from statistics import mean

from editor_benchmark_report import percentile


STAGES = ("build_us", "layout_us", "prepaint_us", "paint_us", "other_us")


def validate_frame(frame):
    if sum(frame[k] for k in STAGES) != frame["total_us"]:
        raise ValueError("stage times do not sum to the recorded draw")


def summarize(report):
    if report["mode"] != "headless-workspace-cpu" or report["schema"] not in (1, 2):
        raise ValueError("not a comment_frames report")
    if report["schema"] == 1:
        # Original reports predate embedded workload definitions. Only their
        # six-operation fixture needs the repository to describe what was run.
        path = Path(__file__).resolve().parents[1] / "crates/workspace/benches/comment_frames/workload-v1.json"
        workload = [dict(op, count=report["pairs"]) for op in json.loads(path.read_text())]
    else:
        workload = report["workload"]
    operations = {op["name"]: op["group"] for op in workload}
    expected = {op["name"]: op["count"] for op in workload}
    if (not operations or len(operations) != len(workload)
            or any(not isinstance(n, int) or n < 1 for n in expected.values())):
        raise ValueError("invalid workload definition")
    groups = defaultdict(list)
    counts = defaultdict(int)
    for sample in report["samples"]:
        op = sample["operation"]
        if op not in expected:
            raise ValueError(f"unexpected operation: {op}")
        counts[op] += 1
        if not sample["input_frames"]:
            raise ValueError(f"no draw for {op}")
        for key, group in [("input_frames", operations[op]), ("followup_frames", "followup")]:
            for frame in sample[key]:
                validate_frame(frame)
                groups[group].append(frame)
    if counts != expected:
        raise ValueError("incomplete workload")
    for group, frames in groups.items():
        totals = [f["total_us"] for f in frames]
        yield [group, str(len(frames)), *(f"{percentile(totals, q)/1000:.2f}" for q in (.5, .95)),
               *(f"{mean(f[k] for f in frames)/1000:.2f}" for k in ("total_us", *STAGES))]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    for path in parser.parse_args().reports:
        report = json.loads(path.read_text())
        builds = sum(s["panel_builds"] for s in report["samples"])
        projections = (sum(s["row_projections"] for s in report["samples"])
                       if report["schema"] == 2 else "not recorded")
        print(f"\n{path.name}: threads={report['threads']}, panel_open={report['panel_open']}, "
              f"panel_builds={builds}, row_projections={projections}. All times in ms.")
        print("group\tframes\tp50\tp95\tmean\tbuild\tlayout\tprepaint\tpaint\tother")
        for row in summarize(report):
            print("\t".join(row))
