"""Aggregate DerivEval analysis packages into bench/results/summary.json (numbers only).

  python3 aggregate.py --model <answer model id> q1=<analysis.json> [q2=<analysis.json>] [q3=<analysis.json>]

Each analysis.json comes from `deriveval report <EXPERIMENT_ID> --json` (its report package). Only metric
names, backend ids, group names and numerator/denominator counts are copied: never row `fields`, question
text, answers or evidence, so no dataset content reaches the committed file.
"""

import argparse
import datetime
import json
import subprocess
from collections import defaultdict
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
DATASET_ZIP = "a480054a4b67ee2b26091d4cc745981bb26616b2376ea19a9d085581a78c1f40"
FRAMEWORK_ZIP = "6e29a6995e94f2fe187252bdac8f3bcfb49fe8a9e0e5cb4c98036362ae664bc0"

ap = argparse.ArgumentParser()
ap.add_argument("--model", required=True, help="answer model used by DerivEval for every backend")
ap.add_argument("--out", default=str(ROOT / "bench" / "results" / "summary.json"))
ap.add_argument("inputs", nargs="+", help="recipe=path/to/analysis.json (recipe: q1, q2 or q3)")
a = ap.parse_args()


def aggregate(rows):
    """{backend: {metric: {...}}} and {backend: {group: {metric: value}}} from analysis rows."""
    buckets = defaultdict(list)
    for r in rows:
        buckets[(r.get("backend") or "?", r.get("metric") or "?", r.get("group") or "all")].append(r)
    totals = defaultdict(lambda: defaultdict(list))
    groups = defaultdict(lambda: defaultdict(dict))
    for (backend, metric, group), members in buckets.items():
        groups[backend][group][metric] = value_of(members)
        totals[backend][metric].extend(members)
    overall = {
        b: {m: {**value_of(ms), "rows": len(ms)} for m, ms in metrics.items()} for b, metrics in totals.items()
    }
    return overall, {b: dict(g) for b, g in groups.items()}


def value_of(members):
    nums = [r.get("numerator") for r in members]
    dens = [r.get("denominator") for r in members]
    if any(n is None for n in nums) or any(d is None or d == 0 for d in dens):
        vals = [r.get("value") for r in members if isinstance(r.get("value"), (int, float))]
        return {"value": (sum(vals) / len(vals)) if vals else None, "numerator": None, "denominator": None}
    if members[0].get("aggregation") == "macro_fraction":
        mean = sum((Fraction(n, d) for n, d in zip(nums, dens)), Fraction(0)) / len(members)
        return {"value": float(mean), "numerator": None, "denominator": None}
    n, d = sum(nums), sum(dens)
    return {"value": n / d if d else None, "numerator": n, "denominator": d}


def git_commit():
    try:
        out = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True, check=True)
        return out.stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "uncommitted"


def folio_models():
    try:
        import tomllib

        cfg = tomllib.loads((ROOT / "folio.toml").read_text())
        return cfg.get("models", {})
    except Exception:  # noqa: BLE001 - informational only
        return {}


subset = json.loads((HERE / "subset.json").read_text())
recipes = {}
for item in a.inputs:
    recipe, _, path = item.partition("=")
    data = json.loads(Path(path).read_text())
    rows = data.get("rows") or []
    overall, by_group = aggregate(rows)
    recipes[recipe] = {"backends": overall, "groups": by_group, "rows": len(rows)}

summary = {
    "schema": "folio-bench/v1",
    "generated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
    "git_commit": git_commit(),
    "dataset": {
        "name": "DeriveMem (MemDerive)",
        "release": subset["dataset_version"],
        "zip_sha256": DATASET_ZIP,
        "framework": "DerivEval",
        "framework_zip_sha256": FRAMEWORK_ZIP,
        "included": False,
    },
    "sample": {
        "world": subset["world"],
        "questions": len(subset["question_ids"]),
        "families": subset["families"],
        "rule": subset["rule"],
        "seed": subset["seed"],
        "ids_sha256": subset["ids_sha256"],
    },
    "answer_model": a.model,
    "folio_models": folio_models(),
    "recipes": recipes,
    "notes": [
        "Q1 = answer quality on the sampled questions; Q2 = diagnosis on the shape-40 panel; "
        "Q3 = maintenance across five checkpoints of the event history.",
        "Every backend uses the same answer model and DerivEval's deterministic scoring.",
        "Sample-only result: one world and 40 questions, not the full 1,503-question benchmark.",
    ],
}
out = Path(a.out)
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text(json.dumps(summary, indent=2) + "\n")
print("wrote", out)
