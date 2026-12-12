//! Cubic smoothing spline with a fixed smoothing parameter, the Matlab `csaps(x, y, p, xx)` call.
//!
//! The spline minimises `p Σ (yᵢ - f(xᵢ))² + (1 - p) ∫ (f″)²` with unit weights (de Boor's
//! `SMOOTH` as implemented by Reinsch). `p = 1` interpolates, `p = 0` is the least-squares line.
//! Repeated sites are merged into their mean value with summed weights, as `csaps` does.
//! Evaluation outside the data range extends the first or last polynomial piece.

/// Piecewise cubic in Matlab `pp` form, one cubic per interval between breaks.
#[derive(Debug, Clone)]
pub struct PiecewiseCubic {
    breaks: Vec<f64>,
    /// `coefficients[k] = [a, b, c, d]` for `a s³ + b s² + c s + d` with `s = x - breaks[k]`.
    coefficients: Vec<[f64; 4]>,
}

impl PiecewiseCubic {
    /// Evaluates the spline at `point`.
    #[must_use]
    pub fn eval(&self, point: f64) -> f64 {
        if point.is_nan() {
            return f64::NAN;
        }
        let piece = self.piece_index(point);
        let [cubic, quadratic, linear, constant] = self.coefficients[piece];
        let offset = point - self.breaks[piece];
        ((cubic * offset + quadratic) * offset + linear) * offset + constant
    }

    /// Evaluates the spline at every point of `points`.
    #[must_use]
    pub fn eval_many(&self, points: &[f64]) -> Vec<f64> {
        points.iter().map(|&point| self.eval(point)).collect()
    }

    fn piece_index(&self, point: f64) -> usize {
        let last = self.coefficients.len() - 1;
        // Index of the last break not above the point, clamped to the existing pieces.
        let upper = self.breaks.partition_point(|&boundary| boundary <= point);
        upper.saturating_sub(1).min(last)
    }
}

/// Reasons a smoothing spline cannot be built.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CsapsError {
    /// Fewer than two distinct sites remain.
    #[error("csaps needs at least two distinct data sites, got {0}")]
    TooFewSites(usize),
    /// Sites and values differ in length.
    #[error("csaps got {sites} sites and {values} values")]
    LengthMismatch {
        /// Number of sites.
        sites: usize,
        /// Number of values.
        values: usize,
    },
    /// A site or value is not finite.
    #[error("csaps data must be finite")]
    NotFinite,
    /// The smoothing parameter lies outside `[0, 1]`.
    #[error("csaps smoothing parameter {0} is outside [0, 1]")]
    InvalidSmoothing(f64),
}

/// Fits the smoothing spline through the input sites and values with parameter `smoothing`.
///
/// # Errors
/// Returns an error when fewer than two distinct sites remain, when inputs differ in length or
/// contain non-finite values, or when `smoothing` is outside `[0, 1]`.
pub fn fit(
    input_sites: &[f64],
    input_values: &[f64],
    smoothing: f64,
) -> Result<PiecewiseCubic, CsapsError> {
    if input_sites.len() != input_values.len() {
        return Err(CsapsError::LengthMismatch {
            sites: input_sites.len(),
            values: input_values.len(),
        });
    }
    if !(0.0..=1.0).contains(&smoothing) {
        return Err(CsapsError::InvalidSmoothing(smoothing));
    }
    if input_sites
        .iter()
        .chain(input_values)
        .any(|value| !value.is_finite())
    {
        return Err(CsapsError::NotFinite);
    }
    let (sites, values, weights) = merge_repeated_sites(input_sites, input_values);
    let site_count = sites.len();
    if site_count < 2 {
        return Err(CsapsError::TooFewSites(site_count));
    }
    let spacing: Vec<f64> = sites.windows(2).map(|pair| pair[1] - pair[0]).collect();
    if site_count == 2 {
        let slope = (values[1] - values[0]) / spacing[0];
        return Ok(PiecewiseCubic {
            breaks: sites,
            coefficients: vec![[0.0, 0.0, slope, values[0]]],
        });
    }
    let slopes: Vec<f64> = values
        .windows(2)
        .zip(&spacing)
        .map(|(pair, gap)| (pair[1] - pair[0]) / gap)
        .collect();
    let interior = site_count - 2;
    let penalty = 6.0 * (1.0 - smoothing);
    let inverse_spacing: Vec<f64> = spacing.iter().map(|gap| 1.0 / gap).collect();
    let inverse_weight: Vec<f64> = weights.iter().map(|weight| 1.0 / weight).collect();

    // Qᵀ is (n-2)×n with row i holding 1/hᵢ, -(1/hᵢ + 1/hᵢ₊₁), 1/hᵢ₊₁ at columns i, i+1, i+2.
    let stencil = |row: usize| {
        [
            inverse_spacing[row],
            -(inverse_spacing[row] + inverse_spacing[row + 1]),
            inverse_spacing[row + 1],
        ]
    };
    // A = 6(1-p) QᵀW⁻¹Q + p R is symmetric pentadiagonal, stored as its three upper diagonals.
    let mut main_diagonal = vec![0.0; interior];
    let mut first_upper_diagonal = vec![0.0; interior.saturating_sub(1)];
    let mut second_upper_diagonal = vec![0.0; interior.saturating_sub(2)];
    for row in 0..interior {
        let current_stencil = stencil(row);
        // (QᵀW⁻¹Q)[i][j] = Σ_k Qᵀ[i][k] Qᵀ[j][k] / w_k over the shared columns k.
        main_diagonal[row] = (0..3)
            .map(|column| {
                current_stencil[column] * current_stencil[column] * inverse_weight[row + column]
            })
            .sum::<f64>()
            * penalty
            + smoothing * 2.0 * (spacing[row] + spacing[row + 1]);
        if row + 1 < interior {
            let adjacent_stencil = stencil(row + 1);
            let shared = current_stencil[1] * adjacent_stencil[0] * inverse_weight[row + 1]
                + current_stencil[2] * adjacent_stencil[1] * inverse_weight[row + 2];
            first_upper_diagonal[row] = shared * penalty + smoothing * spacing[row + 1];
        }
        if row + 2 < interior {
            let adjacent_stencil = stencil(row + 2);
            second_upper_diagonal[row] =
                current_stencil[2] * adjacent_stencil[0] * inverse_weight[row + 2] * penalty;
        }
    }
    let slope_differences: Vec<f64> = slopes.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let curvature = solve_pentadiagonal(
        &main_diagonal,
        &first_upper_diagonal,
        &second_upper_diagonal,
        &slope_differences,
    );

    let mut padded_curvature = Vec::with_capacity(site_count);
    padded_curvature.push(0.0);
    padded_curvature.extend_from_slice(&curvature);
    padded_curvature.push(0.0);
    let curvature_slopes: Vec<f64> = padded_curvature
        .windows(2)
        .zip(&spacing)
        .map(|(pair, gap)| (pair[1] - pair[0]) / gap)
        .collect();
    let mut padded_curvature_slopes = Vec::with_capacity(site_count + 1);
    padded_curvature_slopes.push(0.0);
    padded_curvature_slopes.extend_from_slice(&curvature_slopes);
    padded_curvature_slopes.push(0.0);
    let fitted: Vec<f64> = (0..site_count)
        .map(|row| {
            values[row]
                - penalty
                    * inverse_weight[row]
                    * (padded_curvature_slopes[row + 1] - padded_curvature_slopes[row])
        })
        .collect();
    let scaled_curvature: Vec<f64> = padded_curvature
        .iter()
        .map(|value| smoothing * value)
        .collect();
    let coefficients = (0..site_count - 1)
        .map(|column| {
            let cubic = (scaled_curvature[column + 1] - scaled_curvature[column]) / spacing[column];
            let quadratic = 3.0 * scaled_curvature[column];
            let linear = (fitted[column + 1] - fitted[column]) / spacing[column]
                - spacing[column] * (2.0 * scaled_curvature[column] + scaled_curvature[column + 1]);
            [cubic, quadratic, linear, fitted[column]]
        })
        .collect();
    Ok(PiecewiseCubic {
        breaks: sites,
        coefficients,
    })
}

/// Fits and evaluates in one call, `csaps(x, y, p, xx)`.
///
/// # Errors
/// See [`fit`].
pub fn csaps(
    sites: &[f64],
    values: &[f64],
    smoothing: f64,
    points: &[f64],
) -> Result<Vec<f64>, CsapsError> {
    Ok(fit(sites, values, smoothing)?.eval_many(points))
}

fn merge_repeated_sites(
    input_sites: &[f64],
    input_values: &[f64],
) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut order: Vec<usize> = (0..input_sites.len()).collect();
    order.sort_by(|&left, &right| input_sites[left].total_cmp(&input_sites[right]));
    let mut sites: Vec<f64> = Vec::with_capacity(input_sites.len());
    let mut sums: Vec<f64> = Vec::with_capacity(input_sites.len());
    let mut weights: Vec<f64> = Vec::with_capacity(input_sites.len());
    for position in order {
        if sites.last() == Some(&input_sites[position]) {
            if let (Some(sum), Some(weight)) = (sums.last_mut(), weights.last_mut()) {
                *sum += input_values[position];
                *weight += 1.0;
            }
        } else {
            sites.push(input_sites[position]);
            sums.push(input_values[position]);
            weights.push(1.0);
        }
    }
    let values = sums
        .iter()
        .zip(&weights)
        .map(|(sum, weight)| sum / weight)
        .collect();
    (sites, values, weights)
}

/// Solves `A u = b` for a symmetric positive definite pentadiagonal `A` by banded `LDLᵀ`.
fn solve_pentadiagonal(
    main_diagonal: &[f64],
    first_upper_diagonal: &[f64],
    second_upper_diagonal: &[f64],
    slope_differences: &[f64],
) -> Vec<f64> {
    let row_count = main_diagonal.len();
    let mut pivots = vec![0.0; row_count];
    let mut first_lower_diagonal = vec![0.0; row_count.saturating_sub(1)];
    let mut second_lower_diagonal = vec![0.0; row_count.saturating_sub(2)];
    for row in 0..row_count {
        let mut value = main_diagonal[row];
        if row >= 1 {
            value -=
                first_lower_diagonal[row - 1] * first_lower_diagonal[row - 1] * pivots[row - 1];
        }
        if row >= 2 {
            value -=
                second_lower_diagonal[row - 2] * second_lower_diagonal[row - 2] * pivots[row - 2];
        }
        pivots[row] = value;
        if row + 1 < row_count {
            let mut off_diagonal = first_upper_diagonal[row];
            if row >= 1 {
                off_diagonal -= first_lower_diagonal[row - 1]
                    * second_lower_diagonal[row - 1]
                    * pivots[row - 1];
            }
            first_lower_diagonal[row] = off_diagonal / pivots[row];
        }
        if row + 2 < row_count {
            second_lower_diagonal[row] = second_upper_diagonal[row] / pivots[row];
        }
    }
    let mut solution = slope_differences.to_vec();
    for row in 0..row_count {
        if row >= 1 {
            solution[row] -= first_lower_diagonal[row - 1] * solution[row - 1];
        }
        if row >= 2 {
            solution[row] -= second_lower_diagonal[row - 2] * solution[row - 2];
        }
    }
    for row in 0..row_count {
        solution[row] /= pivots[row];
    }
    for row in (0..row_count).rev() {
        if row + 1 < row_count {
            solution[row] -= first_lower_diagonal[row] * solution[row + 1];
        }
        if row + 2 < row_count {
            solution[row] -= second_lower_diagonal[row] * solution[row + 2];
        }
    }
    solution
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64, tolerance: f64) -> bool {
        (actual - expected).abs() <= tolerance * (1.0 + expected.abs())
    }

    #[test]
    fn interpolates_at_unit_smoothing() {
        let sites = [0.0, 1.0, 2.5, 4.0, 5.0];
        let values = [1.0, 3.0, 2.0, 5.0, 4.0];
        let spline = fit(&sites, &values, 1.0).unwrap();
        for (site, expected) in sites.iter().zip(&values) {
            assert!(close(spline.eval(*site), *expected, 1e-12), "{site}");
        }
    }

    #[test]
    fn least_squares_line_at_zero_smoothing() {
        let sites = [0.0, 1.0, 2.0, 3.0, 4.0];
        let values = [1.0, 2.5, 2.0, 4.5, 5.0];
        // Ordinary least squares line: slope 1, intercept 1.
        let spline = fit(&sites, &values, 0.0).unwrap();
        for site in [-1.0, 0.0, 2.0, 4.0, 6.0] {
            assert!(close(spline.eval(site), 1.0 + site, 1e-10), "{site}");
        }
    }

    #[test]
    fn matches_reference_values() {
        // Python csaps 1.3.3 (espdev port of Matlab csaps): csaps(x, y, 0.85)(xi).
        let sites = [1.0, 2.0, 4.0, 5.0, 7.0, 8.0, 10.0];
        let values = [2.0, 3.5, 3.0, 6.0, 5.0, 7.5, 7.0];
        let spline = fit(&sites, &values, 0.85).unwrap();
        let reference = include!("../tests/fixtures/csaps_reference.in");
        for (site, expected) in reference {
            assert!(
                close(spline.eval(site), expected, 1e-10),
                "x={site} got {} want {expected}",
                spline.eval(site)
            );
        }
    }

    #[test]
    fn merges_repeated_sites() {
        let spline = fit(&[0.0, 1.0, 1.0, 2.0], &[0.0, 1.0, 3.0, 4.0], 1.0).unwrap();
        assert!(close(spline.eval(1.0), 2.0, 1e-12));
    }
}
