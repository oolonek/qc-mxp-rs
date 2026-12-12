"""Statistical comparison of Monte-Carlo runs: several seeds of the Rust port against several seeds
of the original code under Octave, on the same data and configuration.

Usage: python seeds.py <matrix_dir> <label> --rust <dir>... --octave <dir>...
Prints a Markdown summary.
"""

import argparse
import os

import numpy as np
import pandas as pd

from compare import load_octave, load_rust, STAT_FIELDS


def complete_column(field, batches):
    return len(batches) * len(STAT_FIELDS) + STAT_FIELDS.index(field)


def flag_rate(first, second):
    """Share of features whose mean qcRSD differs between two groups of runs by more than 1.96 Welch standard errors."""
    gap = np.abs(np.nanmean(first, axis=0) - np.nanmean(second, axis=0))
    error = np.sqrt(np.nanvar(first, axis=0, ddof=1) / len(first) + np.nanvar(second, axis=0, ddof=1) / len(second))
    varying = np.isfinite(gap) & (error > 0)
    return float(np.mean(gap[varying] / error[varying] > 1.96))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("matrix_dir")
    parser.add_argument("label")
    parser.add_argument("--rust", nargs="+", required=True)
    parser.add_argument("--octave", nargs="+", required=True)
    arguments = parser.parse_args()
    uid = [line.strip() for line in open(f"{arguments.matrix_dir}/uid.txt") if line.strip()]
    batches = sorted(pd.read_csv(f"{arguments.matrix_dir}/meta.csv")["Batch"].unique())
    runs = {"Rust": [load_rust(d, uid, batches) for d in arguments.rust],
            "Octave": [load_rust(d, uid, batches) if os.path.exists(f"{d}/Feature_QCRSC.csv") else load_octave(d, uid)
                       for d in arguments.octave]}
    kept = runs["Octave"][0]["kept"]
    for name, group in runs.items():
        for run in group:
            if run["kept"] != kept:
                raise ValueError(f"{name} pre-filter differs from the Octave one")
    column = complete_column("qcRSD", batches)
    rsd = {name: np.array([run["stats"][:, column] for run in group]) for name, group in runs.items()}
    gamma = {name: np.concatenate([run["gamma"].ravel() for run in group]) for name, group in runs.items()}

    print(f"### {arguments.label}\n")
    print(f"{len(kept)} corrected features, {len(arguments.rust)} Rust seeds, {len(arguments.octave)} Octave seeds.\n")
    print("| quantity | Rust (mean ± sd over seeds) | original under Octave (mean ± sd over seeds) |")
    print("|---|---|---|")
    for title, function in [
        ("median qcRSD after correction (%)", lambda values: np.nanmedian(values)),
        ("features with qcRSD < 20 %", lambda values: np.sum(values < 20)),
        ("features with qcRSD < 10 %", lambda values: np.sum(values < 10)),
    ]:
        cells = []
        for name in ("Rust", "Octave"):
            per_run = np.array([function(values) for values in rsd[name]], dtype=float)
            cells.append(f"{per_run.mean():.2f} ± {per_run.std(ddof=1) if len(per_run) > 1 else 0:.2f}")
        print(f"| {title} | {cells[0]} | {cells[1]} |")
    for name in ("Rust", "Octave"):
        values = gamma[name][~np.isnan(gamma[name])]
        gamma[name] = values
    print(f"| median γ | {np.median(gamma['Rust']):.1f} | {np.median(gamma['Octave']):.1f} |")
    print(f"| share of γ = 15 | {np.mean(gamma['Rust'] == 15):.3f} | {np.mean(gamma['Octave'] == 15):.3f} |")

    rust_mean = np.nanmean(rsd["Rust"], axis=0)
    octave_mean = np.nanmean(rsd["Octave"], axis=0)
    within = np.nanstd(rsd["Rust"], axis=0, ddof=1)
    gap = np.abs(rust_mean - octave_mean)
    finite = np.isfinite(gap)
    print()
    print(f"Per feature, the mean qcRSD of the Rust seeds and of the Octave seeds differ by a median of {np.median(gap[finite]):.3f} points "
          f"(95th percentile {np.percentile(gap[finite], 95):.3f}), against a median seed-to-seed standard deviation of "
          f"{np.median(within[finite]):.3f} points within the Rust runs. "
          f"Spearman correlation of the two per-feature means: {pd.Series(rust_mean[finite]).rank().corr(pd.Series(octave_mean[finite]).rank()):.4f}.")
    rate = flag_rate(rsd["Rust"], rsd["Octave"])
    generator = np.random.default_rng(0)
    small = len(rsd["Octave"])
    calibration = []
    for _ in range(200):
        shuffled = rsd["Rust"][generator.permutation(len(rsd["Rust"]))]
        calibration.append(flag_rate(shuffled[small:], shuffled[:small]))
    print(f"A Welch test per feature flags {rate * 100:.1f} % of the features at |z| > 1.96. Splitting the Rust seeds alone into "
          f"groups of {len(rsd['Rust']) - small} and {small} flags {np.median(calibration) * 100:.1f} % "
          f"(5th to 95th percentile over 200 splits {np.percentile(calibration, 5) * 100:.1f} to {np.percentile(calibration, 95) * 100:.1f} %), "
          f"the rate expected from seed noise alone with skewed, discrete qcRSD distributions.")
    histogram = pd.DataFrame({name: pd.Series(values).value_counts(normalize=True) for name, values in gamma.items()}).fillna(0).sort_index()
    print("\nγ distribution (share of feature × batch fits):\n")
    print("| γ | " + " | ".join(str(int(g)) for g in histogram.index) + " |")
    print("|---|" + "---|" * len(histogram.index))
    for name in ("Rust", "Octave"):
        print(f"| {name} | " + " | ".join(f"{v:.2f}" for v in histogram[name]) + " |")
    print()


if __name__ == "__main__":
    main()
