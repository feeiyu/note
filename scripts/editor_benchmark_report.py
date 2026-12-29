"""Print benchmark metrics and optionally enforce explicit performance budgets.

The JSON preserves raw samples, including slow and incorrect frames.
--check exits nonzero for incomplete runs, geometry/source errors, a slow first
view/semantic index, or operations exceeding the CPU budget at p95.
Exit 3 is reserved for a correct run exceeding only the performance budget.
These checks do not certify GPU presentation latency or every Markdown feature.
"""
import argparse
import json
import math
from pathlib import Path


def percentile(values, fraction):
    ordered = sorted(values)
    return ordered[max(0, math.ceil(len(ordered) * fraction) - 1)]


def correctness_failures(report):
    failures = []
    samples = report["samples"]
    if not report.get("completed") or not samples or len(samples) != report.get("expected_samples"):
        failures.append("incomplete benchmark or wrong sample count")
    if report["failures"]:
        failures.append(f'correctness/timeout failures: {report["failures"]}')
    if any(s["semantic_errors"] for s in samples):
        failures.append("operation samples have incorrect block geometry")
    if report.get("first_visible_semantic_errors", 0):
        failures.append("first visible frame has incorrect block geometry")
    if report["final_bytes"] != report["fixture_bytes"]:
        failures.append("edit workload did not restore original byte length")
    return failures


def evaluate(report, cpu_ms=16.7, ready_ms=1000):
    failures = correctness_failures(report)
    samples = report["samples"]
    for key in ("first_visible_ms", "initial_semantic_ms"):
        if report.get(key) is None or report[key] > ready_ms:
            failures.append(f"{key} exceeds {ready_ms}ms")
    groups = {}
    for sample in samples:
        groups.setdefault(sample["operation"], []).append(sample)
    rows = []
    for operation, group in sorted(groups.items()):
        cpu = [s["dispatch_ms"] + s["surface_cpu_ms"] for s in group]
        paint = [s["dispatch_to_paint_ms"] for s in group]
        p95 = percentile(cpu, .95)
        if p95 > cpu_ms:
            failures.append(f"{operation} CPU p95 {p95:.3f}ms > {cpu_ms}ms")
        rows.append((operation, len(group),
                     *(percentile(cpu, p) for p in (.5, .95, .99)), max(cpu),
                     percentile(paint, .95),
                     sum(s["semantic_errors"] > 0 for s in group)))
    return rows, failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--cpu-ms", type=float, default=16.7)
    parser.add_argument("--ready-ms", type=float, default=1000)
    args = parser.parse_args()
    if args.cpu_ms <= 0 or args.ready_ms <= 0:
        parser.error("budgets must be positive")
    report = json.loads(args.report.read_text())
    rows, failures = evaluate(report, args.cpu_ms, args.ready_ms)
    print(f'Mode: {report["mode"]}; bytes: {report["fixture_bytes"]}')
    print(f'First visible: {report["first_visible_ms"]:.3f}ms; '
          f'authoritative geometry ready: {report["initial_semantic_ms"]:.3f}ms')
    print(report["measurement_boundary"])
    print("| Operation | N | CPU p50 | CPU p95 | CPU p99 | CPU max | Dispatch→paint p95 | Incorrect |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|")
    for operation, count, *values, errors in rows:
        print(f"| {operation} | {count} | " + " | ".join(f"{v:.3f}" for v in values)
              + f" | {errors} |")
    print("Gate:", "FAIL" if failures else "PASS")
    for failure in failures:
        print(f"- {failure}")
    if args.check and failures:
        raise SystemExit(1 if correctness_failures(report) else 3)


if __name__ == "__main__":
    main()
