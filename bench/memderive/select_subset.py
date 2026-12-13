"""Deterministic, stratified MemDerive question subset (fits Gemini free-tier limits).

Usage: python3 select_subset.py [--world tripops_w1] [--per-family 8] [--seed 7]
Writes subset.json with question ids only (never dataset text) plus the seed, the
selection rule and a SHA-256 of the id list, so every result can name its subset.
"""

import argparse
import hashlib
import json
import random
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent

ap = argparse.ArgumentParser()
ap.add_argument("--world", default="tripops_w1")
ap.add_argument("--per-family", type=int, default=8)
ap.add_argument("--seed", type=int, default=7)
ap.add_argument("--data", default=str(HERE / "data" / "benchmark" / "data"))
a = ap.parse_args()

gold = json.loads((Path(a.data) / a.world / "gold.json").read_text())
by_family = defaultdict(list)
for g in gold:
    by_family[g["family"]].append(g["query_id"])

rng = random.Random(a.seed)
picked = []
for fam in sorted(by_family):
    ids = sorted(by_family[fam])
    picked += sorted(rng.sample(ids, min(a.per_family, len(ids))))

meta = json.loads((Path(a.data) / a.world / "meta.json").read_text())
out = {
    "world": a.world,
    "dataset_version": meta.get("dataset_version"),
    "rule": f"per family, {a.per_family} question ids sampled with random.Random({a.seed}) from sorted ids",
    "seed": a.seed,
    "per_family": a.per_family,
    "families": {f: sum(1 for q in picked if q in by_family[f]) for f in sorted(by_family)},
    "question_ids": picked,
    "ids_sha256": hashlib.sha256(",".join(picked).encode()).hexdigest(),
}
(HERE / "subset.json").write_text(json.dumps(out, indent=2) + "\n")
print(f"{len(picked)} questions from {a.world}: {out['families']} sha256={out['ids_sha256'][:16]}")
