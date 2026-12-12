#!/usr/bin/env bash
# Runs the original QC:MXP Matlab code under GNU Octave and the Rust port on one data set, then compares.
# Usage: run_comparison.sh <label> <config.json> <seed> -- <qcmxp data arguments>
# Needs: QCMXP_ORIGINAL_SRC (QC-MXP/mlapp/src), the `qcmxp-octave` conda environment with the
# Octave `splines` package, `uv`, and the `qcmxp` binary in QCMXP_BIN.
set -euo pipefail
label=$1 config=$2 seed=$3
shift 4
here=$(cd "$(dirname "$0")" && pwd)
work=${QCMXP_COMPARE_DIR:-/tmp/qcmxp-cmp}/$label
bin=${QCMXP_BIN:-qcmxp}
mkdir -p "$work"
"$bin" export-matrix "$@" --out "$work/matrix"
"$bin" run "$@" --config "$config" --seed "$seed" --out "$work/rust"
mamba run -n qcmxp-octave octave-cli --no-gui --eval \
  "addpath('$here/octave'); run_reference('$work/matrix','$config','$work/octave',$seed)" 2>&1 | grep -E '^error' -A6 || true
uv run -q --with pandas --with numpy python "$here/compare.py" "$work/matrix" "$work/rust" "$work/octave" "$label" | tee "$work/comparison.json"
