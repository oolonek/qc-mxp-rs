"""Compare a `qcmxp run` output directory with a reference run.

The reference is either an Octave run of the original QC:MXP code (`run_reference.m` output) or a
second `qcmxp run` directory, which gives the Monte-Carlo baseline between two seeds of the port.

Usage: python compare.py <matrix_dir> <rust_out_dir> <reference_out_dir> <label>
Prints one JSON line of agreement metrics.
"""

import json
import os
import sys

import numpy as np
import pandas as pd

STAT_FIELDS = ["qcRSD", "qcRSDlower95CI", "qcRSDupper95CI", "sampleRSD", "sampleRSDlower95CI",
               "sampleRSDupper95CI", "refRSD", "dRatio", "blankRatio", "sampleMissingPerc", "qcMissingPerc"]


def relative_difference(a, b):
    both = ~np.isnan(a) & ~np.isnan(b)
    scale = np.maximum(np.abs(b[both]), 1e-300)
    return np.abs(a[both] - b[both]) / scale, both


def load_rust(directory, uid, batches):
    """Run outputs of `qcmxp run`, laid out as the Octave driver writes them."""
    keep = pd.read_csv(f"{directory}/prefilter.csv")["keep"].to_numpy().astype(bool)
    kept = [u for u, k in zip(uid, keep) if k]
    feature = pd.read_csv(f"{directory}/Feature_QCRSC.csv").set_index("UID").loc[kept]
    groups = [f"B{b}" for b in batches] + [""]
    stats = np.column_stack([feature[f"{field}{suffix}"].to_numpy(dtype=float) if f"{field}{suffix}" in feature.columns
                             else np.full(len(kept), np.nan) for suffix in groups for field in STAT_FIELDS])
    return {
        "keep": keep,
        "kept": kept,
        "z": pd.read_csv(f"{directory}/Data_QCRSC.csv")[kept].to_numpy(dtype=float),
        "gamma": feature[[f"gammaB{b}" for b in batches]].to_numpy(dtype=float),
        "outliers": feature["NumOfQCoutliers"].to_numpy(dtype=float),
        "stats": stats,
        "seconds": None,
    }


def load_octave(directory, uid):
    """Outputs of `run_reference.m`."""
    keep = np.loadtxt(f"{directory}/prefilter.csv", delimiter=",", ndmin=2)[:, -1].astype(bool)
    return {
        "keep": keep,
        "kept": [u for u, k in zip(uid, keep) if k],
        "z": np.loadtxt(f"{directory}/Z.csv", delimiter=",", ndmin=2),
        "gamma": np.loadtxt(f"{directory}/gamma.csv", delimiter=",", ndmin=2),
        "outliers": np.loadtxt(f"{directory}/noutliers.csv", delimiter=",", ndmin=1),
        "stats": np.loadtxt(f"{directory}/stats.csv", delimiter=",", ndmin=2),
        "seconds": float(open(f"{directory}/timing.txt").read().strip()),
    }


def main(matrix_dir, rust_dir, reference_dir, label):
    uid = [line.strip() for line in open(f"{matrix_dir}/uid.txt") if line.strip()]
    batches = sorted(pd.read_csv(f"{matrix_dir}/meta.csv")["Batch"].unique())
    ours = load_rust(rust_dir, uid, batches)
    if os.path.exists(f"{reference_dir}/Feature_QCRSC.csv"):
        theirs = load_rust(reference_dir, uid, batches)
    else:
        theirs = load_octave(reference_dir, uid)
    result = {"dataset": label, "features": len(uid), "prefilter_kept_reference": int(theirs["keep"].sum()),
              "prefilter_kept_rust": int(ours["keep"].sum()),
              "prefilter_identical": bool((ours["keep"] == theirs["keep"]).all())}
    common = [u for u in theirs["kept"] if u in set(ours["kept"])]
    mine = [ours["kept"].index(u) for u in common]
    other = [theirs["kept"].index(u) for u in common]

    rust_z, ref_z = ours["z"][:, mine], theirs["z"][:, other]
    rel, both = relative_difference(rust_z, ref_z)
    mismatched = np.isnan(rust_z) != np.isnan(ref_z)
    result.update({
        "corrected_values": int(both.sum()),
        "missing_pattern_mismatches": int(mismatched.sum()),
        "corrected_max_relative_difference": float(rel.max()) if rel.size else None,
        "corrected_median_relative_difference": float(np.median(rel)) if rel.size else None,
        "corrected_p95_relative_difference": float(np.percentile(rel, 95)) if rel.size else None,
        "corrected_share_within_1e-9": float((rel <= 1e-9).mean()) if rel.size else None,
        "corrected_share_within_1e-2": float((rel <= 1e-2).mean()) if rel.size else None,
    })
    rust_gamma, ref_gamma = ours["gamma"][mine, :], theirs["gamma"][other, :]
    same = (rust_gamma == ref_gamma) | (np.isnan(rust_gamma) & np.isnan(ref_gamma))
    finite = ~np.isnan(rust_gamma) & ~np.isnan(ref_gamma)
    result["gamma_identical_share"] = float(same.mean())
    result["gamma_median_absolute_difference"] = float(np.median(np.abs(rust_gamma[finite] - ref_gamma[finite])))
    result["outlier_count_identical_share"] = float((ours["outliers"][mine] == theirs["outliers"][other]).mean())

    for field_index, field in enumerate(STAT_FIELDS):
        worst = 0.0
        missing = 0
        for group in range(len(batches) + 1):
            column = group * len(STAT_FIELDS) + field_index
            a, b = ours["stats"][mine, column], theirs["stats"][other, column]
            difference, _ = relative_difference(a, b)
            missing += int((np.isnan(a) != np.isnan(b)).sum())
            if difference.size:
                worst = max(worst, float(difference.max()))
        result[f"{field}_max_relative_difference"] = worst
        result[f"{field}_missing_mismatches"] = missing

    complete_rsd = len(batches) * len(STAT_FIELDS)
    a, b = ours["stats"][mine, complete_rsd], theirs["stats"][other, complete_rsd]
    finite = np.isfinite(a) & np.isfinite(b)
    gap = np.abs(a[finite] - b[finite])
    result["qcRSD_median_absolute_difference_points"] = float(np.median(gap))
    result["qcRSD_p95_absolute_difference_points"] = float(np.percentile(gap, 95))
    result["qcRSD_spearman"] = float(pd.Series(a[finite]).rank().corr(pd.Series(b[finite]).rank()))
    result["qcRSD_median_rust"] = float(np.median(a[finite]))
    result["qcRSD_median_reference"] = float(np.median(b[finite]))
    result["reference_correction_seconds"] = theirs["seconds"]
    print(json.dumps(result))


if __name__ == "__main__":
    main(*sys.argv[1:5])
