"""Synthetic digraph on stdout: gen.py rand|tree|pref NODES SEED"""
import random
import sys

kind, n, r = sys.argv[1], int(sys.argv[2]), random.Random(int(sys.argv[3]))
edges = []
if kind == "rand":  # sparse random DAG, 1.5 edges per node
    edges = [sorted(r.sample(range(n), 2)) for _ in range(n * 3 // 2)]
elif kind == "tree":  # tree plus 30% extra local edges
    edges = [(r.randrange(max(0, i - 200), i), i) for i in range(1, n)]
    for _ in range(n * 3 // 10):
        a = r.randrange(n - 1)
        edges.append((a, min(n - 1, a + r.randrange(1, 60))))
elif kind == "pref":  # preferential attachment, 2 edges per node
    ends = [0]
    for i in range(1, n):
        for _ in range(2):
            j = r.choice(ends)
            edges.append((j, i))
            ends += [j, i]
print("digraph G{", *(f"n{a}->n{b}" for a, b in edges), "}", sep="\n")
