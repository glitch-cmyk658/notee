#!/usr/bin/env python3
"""Compare release binaries on a disposable Linux vault. No user notes or reminders."""
import argparse
import json
import os
from pathlib import Path
import resource
import statistics
import subprocess
import tempfile
import time


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("expected a positive integer")
    return number


def measure(binary, command, root, env):
    beat = root / ".state/daemon.json"
    beat.unlink(missing_ok=True)
    start = time.monotonic()
    argv = [binary, "--root", root, command]
    if command == "run":
        argv.append(root / ".query.md")
    with subprocess.Popen(argv, cwd=root, env=env, stdout=subprocess.DEVNULL) as child:
        if command == "daemon":
            try:
                while child.poll() is None and time.monotonic() - start < 30:
                    if beat.exists() and json.loads(beat.read_text())["evaluated_ms"]:
                        elapsed = time.monotonic() - start
                        time.sleep(0.05)
                        fields = Path(f"/proc/{child.pid}/status").read_text().splitlines()
                        rss = {line.split(":")[0]: int(line.split()[1]) / 1024
                               for line in fields if line.startswith(("VmRSS:", "VmHWM:"))}
                        return elapsed * 1000, rss["VmHWM"], rss["VmRSS"]
                    time.sleep(0.005)
                raise RuntimeError("daemon failed to complete the first tick within 30s")
            finally:
                child.terminate()
        _, status, usage = os.wait4(child.pid, 0)
        child.returncode = os.waitstatus_to_exitcode(status)
        if child.returncode:
            raise RuntimeError(f"{command} exited with {child.returncode}")
        return (time.monotonic() - start) * 1000, usage.ru_maxrss / 1024, None


def benchmark(binary, args):
    with tempfile.TemporaryDirectory(prefix="notee-bench-") as tmp:
        root = Path(tmp) / "vault"
        root.mkdir()
        env = {"PATH": os.environ["PATH"], "HOME": tmp, "LANG": "C.UTF-8"}
        (root / ".notee").touch()
        # Hidden so this runner is excluded from all vault scans.
        (root / ".query.md").write_text(
            '@query notes = collection="Bench"\n@py\n'
            f'assert len(notes) == {args.notes}\n'
            f'assert sum(len(n["text"]) for n in notes) >= {args.notes * args.kib * 1024}\n@end\n',
            encoding="utf-8",
        )
        line = "Markdown text. " * 6 + "\n"
        for i in range(args.notes):
            header = f'@property collection="Bench" tag="sample"\n# Note {i}\n[[Note 0]]\n'
            count = args.kib * 1024 - len(header)
            body = line * (count // len(line) + 1)
            (root / f"{i}.md").write_text(header + body[:count], encoding="utf-8")
        cache = root / ".state/vault-index.json"
        samples = {}
        for _ in range(args.runs):
            cache.unlink(missing_ok=True)
            for case, command in (("cold", "triggers"), ("warm", "triggers"),
                                  ("edit", "triggers"), ("daemon", "daemon"),
                                  ("query", "run")):
                if case == "edit":
                    with (root / "0.md").open("a") as file:
                        file.write("\n")
                result = measure(binary, command, root, env)
                if not cache.is_file():
                    raise RuntimeError("missing index cache")
                samples.setdefault(case, []).append(result)
        print(f"{binary} ({args.notes} × {args.kib} KiB, median of {args.runs})")
        for case, results in samples.items():
            elapsed, peak, resident = zip(*results)
            suffix = f", RSS {statistics.median(resident):.1f} MiB" if resident[0] else ""
            # wait4 can include the Python parent's RSS before exec. For
            # tiny vaults that upper bound can mask the command's own peak.
            peak_mib = statistics.median(peak)
            floor = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024
            if case != "daemon" and peak_mib <= floor + 1:
                suffix += " (upper bound, near launcher RSS)"
            print(f"  {case:7} {statistics.median(elapsed):7.1f} ms, "
                  f"peak {peak_mib:5.1f} MiB{suffix}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+", type=Path)
    parser.add_argument("--notes", type=positive, default=1000)
    parser.add_argument("--kib", type=positive, default=20)
    parser.add_argument("--runs", type=positive, default=3)
    options = parser.parse_args()
    for path in options.binaries:
        benchmark(path.resolve(strict=True), options)
