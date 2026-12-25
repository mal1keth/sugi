#!/usr/bin/env python3
"""Times sugi, scores its drawings and compares both with Graphviz.

usage: run.py [--ref | --fair] [graph.gv ...]      (default: every graph in the data directory)

--ref first makes missing Graphviz results. --fair times Graphviz again right after ours, so that both
see the same machine, and takes the best of three of anything under 5 s. All limits and
times are CPU time, so other jobs on the machine do not cause failures. Environment:
SUGI_BENCH  data directory, see fetch.sh (~/sugi-bench); Graphviz results are kept in its ref/
SUGI_REF    Graphviz dot ($SUGI_BENCH/gv/bin/dot if there, else dot)
SUGI_BIN    binary to test (target/release/sugi, built first)
SUGI_CAP    CPU seconds allowed per run (120); memory is capped at 2 GB
"""
import glob
import math
import os
import re
import resource
import statistics
import subprocess
import sys
import time

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA = os.environ.get("SUGI_BENCH", os.path.expanduser("~/sugi-bench"))
LOCAL = f"{DATA}/gv/bin/dot"
REF = os.environ.get("SUGI_REF", LOCAL if os.path.exists(LOCAL) else "dot")
BIN = os.environ.get("SUGI_BIN", f"{REPO}/target/release/sugi")
CAP = int(os.environ.get("SUGI_CAP", 120))
OUT = f"{REPO}/target/bench"
# What must not grow. Small counts are noisy, so a loss also needs a difference of `floor`.
METRICS = {"crossings": 5, "edge_len": 1, "area": 1, "bends": 5, "node_overlaps": 1,
           "edge_node_hits": 3, "up_edges": 3}


def complete(path):
    """Whether a run got to the last line of its output."""
    if not os.path.exists(path):
        return False
    with open(path, "rb") as f:
        f.seek(max(0, os.path.getsize(path) - 5))
        return f.read().strip() == b"stop"


def run(binary, graph, out):
    """User seconds, wall seconds, peak MB and whether it worked."""
    def limit():
        resource.setrlimit(resource.RLIMIT_CPU, (CAP, CAP))
        resource.setrlimit(resource.RLIMIT_AS, (2 << 30, 2 << 30))
    start = time.monotonic()
    p = subprocess.Popen([binary, "-Tplain", graph, "-o", out], stderr=subprocess.DEVNULL,
                         preexec_fn=limit)
    _, status, use = os.wait4(p.pid, 0)
    p.returncode = status
    return use.ru_utime, time.monotonic() - start, use.ru_maxrss / 1024, status == 0 and complete(out)


def score(path):
    """Metric name to number."""
    text = subprocess.run([f"{REPO}/target/release/examples/score", "-H", path],
                          capture_output=True, text=True, check=True).stdout
    head, line = (row.split("\t")[1:] for row in text.splitlines())
    return {k: float(v.lstrip("~")) for k, v in zip(head, line)}


def sized(graph, ref, copy):
    """Writes the graph with Graphviz's node sizes, so that font differences do not count.
    Returns the median node height."""
    node = re.compile(rb'^node ("(?:[^"\\]|\\.)*"|\S+) \S+ \S+ (\S+) (\S+)', re.M | re.S)
    with open(graph, "rb") as f, open(ref, "rb") as r, open(copy, "wb") as c:
        text, sizes = f.read(), {m[1]: (m[2], m[3]) for m in node.finditer(r.read())}
        end = text.rindex(b"}")
        c.write(text[:end] + b"\n")
        for name, (w, h) in sizes.items():
            c.write(b"%s [width=%s, height=%s, fixedsize=true]\n" % (name, w, h))
        c.write(text[end:])
    return statistics.median(float(h) for _, h in sizes.values())


def ref_times():
    times = {}
    path = f"{DATA}/ref/times.tsv"
    for line in open(path) if os.path.exists(path) else []:
        name, *rest = line.rstrip("\n").split("\t")
        if len(rest) == 2:
            times[name] = (float(rest[0].split()[0]), rest[1] == "ok")
    return times


def ratio(a, b):
    """Counts may be zero, so compare one more than each."""
    return (a + 1) / (b + 1)


def show(v, digits=2):
    return "-" if v is None else f"{v:.{digits}f}"


def main():
    args = sys.argv[1:]
    make_ref, fair = "--ref" in args, "--fair" in args
    graphs = [a for a in args if not a.startswith("--")]
    graphs = graphs or glob.glob(f"{DATA}/graphs/*.gv") + glob.glob(f"{DATA}/gen/*.gv")
    os.makedirs(OUT, exist_ok=True)
    os.makedirs(f"{DATA}/ref", exist_ok=True)
    subprocess.run(["cargo", "build", "-q", "-j1", "--release", "--bins", "--example", "score"],
                   cwd=REPO, check=True)
    times = ref_times()
    rows, losses, blurred = [], [], []
    print(f"{'graph':26}{'s':>8}{'MB':>6}{'ref s':>8}{'speedup':>9}{'crossings':>10}"
          f"{'length':>8}{'area':>7}{'bends':>7}{'hits':>12}")
    for graph in sorted(graphs, key=os.path.getsize):
        name = os.path.basename(graph).removesuffix(".gv").removeprefix("dot_performance_")
        if os.path.dirname(graph).endswith("/gen"):
            name = "gen_" + name
        ref = f"{DATA}/ref/{name}.plain"
        if name in times and times[name][1] and not complete(ref):
            del times[name]
        if make_ref and name not in times:
            user, wall, _, ok = run(REF, graph, ref)
            times[name] = (user, ok)
            with open(f"{DATA}/ref/times.tsv", "a") as f:
                f.write(f"{name}\t{user:.3f} {wall:.3f}\t{'ok' if ok else 'FAIL'}\n")
        out = f"{OUT}/{name}.plain"
        if os.path.exists(out):
            os.remove(out)
        user, _, mb, ok = run(BIN, graph, out)
        ref_user, ref_ok = times.get(name, (None, False))
        if fair and ok and ref_ok:
            again = f"{OUT}/ref.plain"
            ref_user = run(REF, graph, again)[0]
            for _ in range(2):
                user = min(user, run(BIN, graph, out)[0]) if user < 5 else user
                ref_user = min(ref_user, run(REF, graph, again)[0]) if ref_user < 5 else ref_user
        good = ok
        if ok and ref_ok:  # time the graph as it is, but judge a drawing with equal node sizes
            height = sized(graph, ref, f"{OUT}/sized.gv")
            good = run(BIN, f"{OUT}/sized.gv", out)[3]
        ours, theirs = score(out) if good else None, score(ref) if ref_ok else None
        row = {"graph": name, "ok": good, "user": user, "mb": mb, "ref_user": ref_user,
               "ref_ok": ref_ok, "speedup": ref_user / max(user, 0.001) if ok and ref_user else None}
        both = ours and theirs
        if both:  # Graphviz prints five digits, too few to judge a very large drawing
            step = 10 ** (math.floor(math.log10(max(theirs["width"], theirs["height"]))) - 4)
            if step > 0.05 * height:
                both = False
                blurred.append(f"{name} (rounded to {step:g} in, nodes {height:g} in high)")
        for m in ours or theirs or {}:
            row[m], row["ref_" + m] = ours and ours[m], theirs and theirs[m]
        for m in METRICS if both else []:
            row["x_" + m] = ratio(ours[m], theirs[m])
        rows.append(row)
        hits = f"{row['edge_node_hits']:.0f}/{row['ref_edge_node_hits']:.0f}" if both else "-"
        slow = "" if ref_ok or not ref_user else ">"
        print(f"{name:26}{show(user) if ok else 'FAIL':>8}{mb:6.0f}{slow + show(ref_user):>8}"
              f"{slow + show(row['speedup'], 1):>9}{show(row.get('x_crossings')):>10}"
              f"{show(row.get('x_edge_len')):>8}{show(row.get('x_area')):>7}"
              f"{show(row.get('x_bends')):>7}{hits:>12}", flush=True)
        if not good:
            losses.append((name, "failed"))
        elif ref_ok and user > ref_user * 1.05:
            losses.append((name, f"time {user:.2f}/{ref_user:.2f}"))
        for m, floor in METRICS.items() if both else []:
            if ours[m] > theirs[m] * 1.05 and ours[m] - theirs[m] >= floor:
                losses.append((name, f"{m} {ours[m]:.0f}/{theirs[m]:.0f}"))

    print(f"\nGeometric means, ours / Graphviz, of {len(rows)} graphs (number compared):")
    for key in ["speedup"] + ["x_" + m for m in METRICS]:
        logs = [math.log(r[key]) for r in rows if r["ok"] and r["ref_ok"] and key in r]
        mean = f"{math.exp(sum(logs) / len(logs)):.2f}" if logs else "-"
        print(f"  {key.removeprefix('x_'):15}{mean:>7} ({len(logs)})")
    waiting = [r["graph"] for r in rows if not r["ref_ok"]]
    print(f"Not compared, no complete Graphviz drawing: {len(waiting)}  {' '.join(waiting)}")
    print(f"Quality not compared, Graphviz's output is too coarse: {', '.join(blurred) or 'none'}")
    print("\nLosses over 5% (ours/Graphviz):")
    for name in dict.fromkeys(n for n, _ in losses):
        print(f"{name:26}{', '.join(what for n, what in losses if n == name)}")

    keys = list(dict.fromkeys(k for r in rows for k in r))
    with open(f"{REPO}/bench/results.tsv", "w") as f:
        print(*keys, sep="\t", file=f)
        for r in rows:
            print(*("" if r.get(k) is None else r[k] for k in keys), sep="\t", file=f)


main()
