# Benchmark

sugi against Graphviz 16.1.3, 25 December 2026, on a shared server (AMD EPYC 9645). Times are CPU
seconds for reading a graph and writing `-Tplain`, both tools back to back, best of three below 5 s.
Graphs are the 53 public ones that `bench/fetch.sh` downloads, a few of them near duplicates, and 9
synthetic ones named `gen_`. Reproduce with `bench/fetch.sh` and `bench/run.py --fair`.

Quality is measured on the drawn curves by `examples/score.rs`, the same code for both tools, with
Graphviz's node sizes given to sugi so that fonts make no difference. Length, area and bends are
sugi / Graphviz: below 1 is better. A dash means Graphviz's five-digit output is too coarse to
score. `concentrate` is switched off in the 8 graphs that use it, since sugi does not support it.

| Graph | sugi s | Graphviz s | Speedup | Crossings, sugi / Graphviz | Length | Area | Bends |
|---|---|---|---|---|---|---|---|
| networkmap_Dot | 0.004 | 0.02 | 5.3× | 6 / 7 | 1.01 | 1.02 | 7.08 |
| broken | 0.011 | 0.03 | 2.9× | 3 / 16 | 0.97 | 1.08 | 2.37 |
| oneNode519Edges | 0.00 | 0.03 | 12× | 20 / 19,288 | 1.01 | 1.01 | 0.92 |
| issue1569_0 | 0.014 | 0.04 | 3.1× | 55 / 418 | 0.57 | 1.02 | 0.16 |
| usefulexample | 0.020 | 0.08 | 3.8× | 104 / 756 | 0.43 | 0.91 | 0.93 |
| rearrange0 | 0.00 | 0.08 | 83× | 0 / 0 | 0.99 | 1.00 | 0.62 |
| b102 | 0.023 | 0.08 | 3.6× | 4,052 / 5,920 | 0.95 | 0.86 | 0.85 |
| gen_tree_500 | 0.016 | 0.09 | 5.5× | 1,472 / 2,750 | 0.73 | 0.78 | 0.76 |
| MODusefulexample | 0.026 | 0.09 | 3.4× | 104 / 754 | 0.43 | 0.91 | 0.93 |
| gen_rand_500 | 0.020 | 0.10 | 5.2× | 8,775 / 16,836 | 0.72 | 0.77 | 0.89 |
| issue2088_0_Dot | 0.020 | 0.15 | 7.8× | 22,629 / 38,042 | 0.71 | 0.77 | 1.24 |
| fromTwitter | 0.024 | 0.20 | 8.4× | 147,343 / 189,428 | 1.08 | 0.98 | 1.56 |
| gen_tree_1000 | 0.036 | 0.22 | 6.0× | 3,515 / 5,632 | 0.79 | 0.81 | 0.82 |
| root | 0.057 | 0.31 | 5.4× | 3,246 / 3,874 | 1.03 | 0.73 | 1.51 |
| fred0 | 0.00 | 0.32 | 97× | 0 / 3 | 0.16 | 0.47 | 0.01 |
| gen_rand_1000 | 0.055 | 0.43 | 7.8× | 34,820 / 74,480 | 0.77 | 0.81 | 0.93 |
| gen_pref_500 | 0.074 | 0.54 | 7.3× | 16,712 / 22,656 | 0.68 | 0.65 | 0.83 |
| badvoro | 0.067 | 0.56 | 8.4× | 8,429 / 16,197 | 0.69 | 0.77 | 0.81 |
| gen_tree_2000 | 0.08 | 0.99 | 12× | 8,382 / 14,250 | 0.74 | 0.83 | 0.82 |
| gen_pref_1000 | 0.166 | 1.59 | 9.6× | 71,808 / 117,410 | 0.72 | 0.68 | 0.83 |
| gen_rand_2000 | 0.14 | 1.65 | 12× | 158,584 / 327,219 | 0.75 | 0.81 | 0.98 |
| b103 | 0.18 | 2.14 | 12× | 112,016 / 210,986 | 0.48 | 0.45 | 0.73 |
| clusterHighDegreeTest1 | 0.10 | 3.34 | 32× | 23,335 / 35,335 | 0.67 | 0.63 | 0.67 |
| issue2222b_0 | 0.08 | 4.44 | 53× | – | – | – | – |
| gen_pref_2000 | 0.40 | 11.47 | 28× | 309,876 / 555,295 | 0.77 | 0.72 | 0.85 |
| ftzz | 0.14 | 20.93 | 151× | – | – | – | – |
| clusterHighDegreeTest2 | 0.14 | 21.54 | 153× | 36,770 / 53,879 | 0.66 | 0.42 | 0.56 |
| issue2108_0 | 0.50 | 35.55 | 71× | – | – | – | – |
| tests1172_1 | 1.15 | 38.61 | 33× | – | – | – | – |
| issue1172_0 | 1.18 | 39.69 | 34× | – | – | – | – |
| candidate | 0.06 | 40.85 | 741× | – | – | – | – |
| b100 | 0.55 | 54.87 | 100× | – | – | – | – |
| b104 | 0.56 | 59.88 | 107× | – | – | – | – |
| issue2095_0 | 0.17 | 151.09 | 880× | 146 / 224 | 0.93 | 0.78 | 0.86 |
| clusterHighDegreeTest3 | 0.28 | 180.33 | 644× | 80,214 / 132,030 | 0.52 | 0.25 | 0.51 |
| repro0 | 0.33 | 235.25 | 706× | 1,973 / 2,748 | 0.88 | 0.65 | 0.81 |
| clusterHighDegreeTest4 | 0.31 | 267.68 | 861× | 81,911 / 113,238 | 0.49 | 0.40 | 0.48 |

## Graphs that Graphviz did not finish

Graphviz was stopped after about 120 CPU seconds on these (one after 87), so there is nothing to
compare. sugi's CPU seconds:

shorterGraph1 0.18, regressionTest_2646 0.25, forum2740_0 0.25, junko 0.26, universe 0.26,
issue1652_0 0.28, issue1864_0_shorter 0.42, graph_simplex_1 0.45, 2854_0 0.46,
clusterHighDegreeTest5 0.56, issue2064_10 0.57, icfg_final 0.57, view 0.59,
clusterHighDegreeTest6 0.60, go_parser 1.02, clusterHighDegreeTest7 1.06, issue2064_0 1.19,
issue2621_0 1.28, issue456_0 1.45, veryWide0 1.62, bevy 1.79, 4elt 1.92, world 2.79, issue1864_0
2.88, ns 5.61.
