"""Measure explicit NoteE runs and reading their last output in a temporary vault."""
import argparse
import json
import os
from pathlib import Path
import random
import statistics
import subprocess
import tempfile
import time


REPORT = """# Latency report
[[Baseline]] [[Candidate]]
@query samples = tag="latency" sort=path
@input rounds="10000"
@py
from random import Random

assert [n["title"] for n in samples] == ["Baseline", "Candidate"]
before, after = [[int(x) for x in n["text"].splitlines()[2:]] for n in samples]
assert len(before) == len(after) == 500

def p95(values):
    return sorted(values)[474]

print("p95 delta:", p95(after) - p95(before))
rng = Random(42)
deltas = sorted(p95(rng.choices(after, k=500)) - p95(rng.choices(before, k=500))
                for _ in range(int(rounds)))
if deltas:
    print("bootstrap interval:", deltas[249], deltas[9749])
@end
"""


def preview(binary, root, env, cached):
    argv = [binary, "--root", root, "--json", "preview", "report.md"]
    if cached:
        argv.append("--cached")
    with tempfile.TemporaryFile() as output:
        start = time.perf_counter_ns()
        with subprocess.Popen(argv, cwd=root, env=env, stdout=output) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode:
                raise RuntimeError(f"preview exited with {child.returncode}")
        output.seek(0)
        result = json.load(output)["preview"]
        elapsed = time.perf_counter_ns() - start
        assert result["status"] == ("unverified" if cached else "matched")
        return elapsed, usage.ru_maxrss / 1024, result["last_success"]["stdout"]


def benchmark(binary, runs, extra_notes, measure_preview):
    with tempfile.TemporaryDirectory(prefix="notee-render-") as home:
        root = Path(home) / "vault"
        root.mkdir()
        env = {"PATH": os.environ["PATH"], "HOME": home, "LANG": "C.UTF-8"}
        (root / ".notee").touch()
        (root / "report.md").write_text(REPORT, encoding="utf-8")
        rng = random.Random(7)
        for title, offset in (("Baseline", 0), ("Candidate", 10)):
            data = "".join(f"{rng.randrange(100, 201) + offset}\n" for _ in range(500))
            (root / f"{title}.md").write_text(
                f'@property tag="latency"\n# {title}\n{data}', encoding="utf-8"
            )

        for index in range(extra_notes):
            text = f"# Extra {index}\n" + ("Unrelated Markdown. " * 5 + "\n") * 204
            (root / f"extra-{index}.md").write_text(text[:20480], encoding="utf-8")

        def run(rounds):
            argv = [binary, "--root", root, "--json", "run", "report.md",
                    "--input", f"rounds={rounds}"]
            return json.loads(subprocess.check_output(argv, cwd=root, env=env))

        run(0)  # Prime the vault index before timing.
        timings = {"query + p95": [], "query + p95 + bootstrap": [], "read state only": []}
        peaks = {}
        for _ in range(runs):
            start = time.perf_counter_ns()
            simple = run(0)
            middle = time.perf_counter_ns()
            full = run(10000)
            end = time.perf_counter_ns()
            cached = json.loads(Path(full["state_path"]).read_bytes())
            read = time.perf_counter_ns()
            assert full["stdout"].startswith(simple["stdout"] + "bootstrap interval:")
            assert cached["stdout"] == full["stdout"]
            timings["query + p95"].append(middle - start)
            timings["query + p95 + bootstrap"].append(end - middle)
            timings["read state only"].append(read - end)
            if measure_preview:
                for case, cached_only in [("cached preview", True), ("verified preview", False)]:
                    elapsed, peak, text = preview(binary, root, env, cached_only)
                    assert text == full["stdout"]
                    timings.setdefault(case, []).append(elapsed)
                    peaks.setdefault(case, []).append(peak)
        for case, samples in timings.items():
            # Linux wait4 can include the Python parent's RSS before exec.
            peak = f", peak RSS <= {statistics.median(peaks[case]):.1f} MiB" if case in peaks else ""
            print(f"{case}: {statistics.median(samples) / 1e6:.3f} ms (median of {runs}){peak}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--preview", action="store_true", help="also measure the preview CLI on Linux")
    parser.add_argument("--extra-notes", type=int, default=0, help="add unrelated 20 KiB notes")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if args.extra_notes < 0:
        parser.error("--extra-notes must be non-negative")
    benchmark(args.binary.resolve(strict=True), args.runs, args.extra_notes, args.preview)
