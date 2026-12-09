#!/usr/bin/env python3
import argparse
import json
import re
from dataclasses import dataclass


WORKLOAD_LABELS = {
    "build_primary_key_index": "Build PrimaryKey index",
    "lookup_primary_key_index": "Lookup PrimaryKey index",
    "build_hash_index": "Build Hash index",
    "lookup_hash_index": "Lookup Hash index",
    "roundtrip_snapshot_memory": "Round-trip snapshot (memory)",
}

GO_BENCHMARK_MAP = {
    "BenchmarkBuildPrimaryKeyIndexJMHAligned": ("build_primary_key_index", 2),
    "BenchmarkLookupPrimaryKeyIndexJMHAligned": ("lookup_primary_key_index", 2),
    "BenchmarkBuildHashIndexJMHAligned": ("build_hash_index", 2),
    "BenchmarkLookupHashIndexJMHAligned": ("lookup_hash_index", 2),
    "BenchmarkRoundTripSnapshotMemoryJMHAligned": ("roundtrip_snapshot_memory", 2),
    # Fallbacks for older benchmark outputs without JMH-aligned variants.
    "BenchmarkBuildPrimaryKeyIndex": ("build_primary_key_index", 1),
    "BenchmarkLookupPrimaryKeyIndex": ("lookup_primary_key_index", 1),
    "BenchmarkBuildHashIndex": ("build_hash_index", 1),
    "BenchmarkLookupHashIndex": ("lookup_hash_index", 1),
    "BenchmarkRoundTripSnapshotMemory": ("roundtrip_snapshot_memory", 1),
}

JAVA_BENCHMARK_MAP = {
    "com.netflix.hollow.core.index.key.HollowPrimaryKeyIndexBenchmark.BuildHollowPrimaryKeyIndexBenchmark.buildIndex": "build_primary_key_index",
    "com.netflix.hollow.core.index.key.HollowPrimaryKeyIndexBenchmark.LoadHollowPrimaryKeyIndexBenchmark.getMatchingOrdinal": "lookup_primary_key_index",
    "com.netflix.hollow.core.index.HollowHashIndexBenchmark.BuildHollowHashIndexBenchmark.buildIndex": "build_hash_index",
    "com.netflix.hollow.core.index.HollowHashIndexBenchmark.LoadHollowHashIndexBenchmark.findMatches": "lookup_hash_index",
    "com.netflix.hollow.core.read.ReadWriteStateEngineTest.roundtripMemory": "roundtrip_snapshot_memory",
}

GO_LINE_PATTERN = re.compile(
    r"^(Benchmark[^\s]+)\s+\d+\s+([0-9.]+)\s+ns/op(?:\s+([0-9.]+)\s+B/op\s+([0-9.]+)\s+allocs/op)?$"
)


@dataclass
class Sample:
    benchmark_name: str
    ns_per_op: float
    bytes_per_op: float | None = None
    allocs_per_op: float | None = None


def parse_go(go_path: str) -> dict[str, Sample]:
    results: dict[str, Sample] = {}
    priorities: dict[str, int] = {}
    with open(go_path, "r", encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            match = GO_LINE_PATTERN.match(line)
            if not match:
                continue
            benchmark_name = re.sub(r"-\d+$", "", match.group(1))
            mapped = GO_BENCHMARK_MAP.get(benchmark_name)
            if mapped is None:
                continue
            workload, priority = mapped
            if priority < priorities.get(workload, 0):
                continue
            bytes_per_op = float(match.group(3)) if match.group(3) is not None else None
            allocs_per_op = float(match.group(4)) if match.group(4) is not None else None
            results[workload] = Sample(
                benchmark_name=benchmark_name,
                ns_per_op=float(match.group(2)),
                bytes_per_op=bytes_per_op,
                allocs_per_op=allocs_per_op,
            )
            priorities[workload] = priority
    return results


def ns_from_jmh_score(score: float, unit: str) -> float:
    unit = unit.strip().lower()
    if unit == "ns/op":
        return score
    if unit == "us/op":
        return score * 1_000
    if unit == "ms/op":
        return score * 1_000_000
    if unit == "s/op":
        return score * 1_000_000_000
    raise ValueError(f"unsupported JMH score unit: {unit}")


def parse_java(java_json_path: str) -> dict[str, Sample]:
    with open(java_json_path, "r", encoding="utf-8") as handle:
        payload = json.load(handle)
    results: dict[str, Sample] = {}
    for entry in payload:
        benchmark = entry.get("benchmark")
        workload = JAVA_BENCHMARK_MAP.get(benchmark)
        if workload is None:
            continue
        metric = entry.get("primaryMetric", {})
        score = float(metric["score"])
        score_unit = str(metric["scoreUnit"])
        results[workload] = Sample(benchmark_name=benchmark, ns_per_op=ns_from_jmh_score(score, score_unit))
    return results


def render_markdown(go_results: dict[str, Sample], java_results: dict[str, Sample]) -> str:
    lines = [
        "# Java vs Go Hollow Performance Comparison",
        "",
        "> Lower ns/op is better. Measurements are environment-sensitive; rerun on your publish target hardware.",
        "",
        "| Workload | Java ns/op | Go ns/op | Go / Java | Go benchmark | Go B/op | Go allocs/op |",
        "| --- | ---: | ---: | ---: | --- | ---: | ---: |",
    ]
    for workload in WORKLOAD_LABELS:
        java_sample = java_results.get(workload)
        go_sample = go_results.get(workload)
        java_ns = f"{java_sample.ns_per_op:,.2f}" if java_sample else "n/a"
        go_ns = f"{go_sample.ns_per_op:,.2f}" if go_sample else "n/a"
        go_name = go_sample.benchmark_name if go_sample else "n/a"
        if java_sample and go_sample:
            ratio = f"{go_sample.ns_per_op / java_sample.ns_per_op:,.2f}x"
        else:
            ratio = "n/a"
        go_bytes = f"{go_sample.bytes_per_op:,.0f}" if go_sample and go_sample.bytes_per_op is not None else "n/a"
        go_allocs = (
            f"{go_sample.allocs_per_op:,.2f}" if go_sample and go_sample.allocs_per_op is not None else "n/a"
        )
        lines.append(
            f"| {WORKLOAD_LABELS[workload]} | {java_ns} | {go_ns} | {ratio} | `{go_name}` | {go_bytes} | {go_allocs} |"
        )
    return "\n".join(lines) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description="Compare Java JMH and Go benchmark outputs.")
    parser.add_argument("--go", required=True, help="Path to Go benchmark text output.")
    parser.add_argument("--java", required=True, help="Path to Java JMH JSON output.")
    parser.add_argument("--out", required=True, help="Path for markdown report output.")
    args = parser.parse_args()

    go_results = parse_go(args.go)
    java_results = parse_java(args.java)
    report = render_markdown(go_results, java_results)
    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write(report)


if __name__ == "__main__":
    main()
