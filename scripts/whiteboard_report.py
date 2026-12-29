"""Validate and summarize headless whiteboard input-to-draw CPU samples."""
import argparse
from collections import defaultdict
import json
from pathlib import Path

from comment_frame_report import validate_frame
from editor_benchmark_report import percentile

BUDGET_US = 16_700


def summarize(report):
    if (report["mode"] != "headless-whiteboard-cpu" or report["schema"] != 1
            or report["elements"] != 10_000 or not report["workload"] or report["rounds"] < 1):
        raise ValueError("invalid whiteboard benchmark")
    samples = report["samples"]
    if [s["operation"] for s in samples] != report["workload"] * report["rounds"]:
        raise ValueError("incomplete or reordered workload")
    groups = defaultdict(list)
    for s in samples:
        if not s["frames"]:
            raise ValueError("input did not redraw")
        for frame in s["frames"]:
            validate_frame(frame)
        groups[s["operation"]].append(s)
    for name, group in groups.items():
        elapsed = [s["elapsed_us"] for s in group]
        stages = (percentile([sum(f[k] for f in s["frames"]) for s in group], .95)
                  for k in ("total_us", "prepaint_us", "paint_us"))
        yield (name, len(group), sum(t > BUDGET_US for t in elapsed),
               percentile(elapsed, .5), percentile(elapsed, .95), percentile(elapsed, .99),
               max(elapsed), percentile([s["dispatch_us"] for s in group], .95),
               *stages)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    report = json.loads(args.report.read_text())
    print("CPU ms; dispatch, draw and paint can overlap. No GPU presentation.")
    print("operation\tN\t>16.7ms\tp50\tp95\tp99\tmax\tdispatch95\tdraw95\tprepaint95\tpaint95")
    slow = []
    for name, count, over, p50, p95, *rest in summarize(report):
        print(name, count, over, *(f"{t/1000:.3f}" for t in (p50, p95, *rest)), sep="\t")
        if p95 > BUDGET_US:
            slow.append(name)
    print("Gate:", "FAIL " + ", ".join(slow) if slow else "PASS")
    if args.check and slow:
        raise SystemExit(3)
