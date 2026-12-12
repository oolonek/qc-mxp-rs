//! Robust polynomial regression with bisquare weights and its prediction interval.
//!
//! Stands in for the Curve Fitting Toolbox calls `fit(t, y, 'polyN', 'Robust', 'Bisquare')` and
//! `predint(mdl, t, level, 'observation', 'off')`. The toolbox source is not public, so this follows
//! its documented algorithm: iteratively reweighted least squares, residuals adjusted by their
//! leverage, scale `MAD / 0.6745`, bisquare tuning constant 4.685.

use nalgebra::{DMatrix, DVector};
use statrs::distribution::{ContinuousCDF, StudentsT};

use crate::numeric;

const TUNING: f64 = 4.685;
const MAX_ITERATIONS: usize = 50;

/// A fitted polynomial `b₀ tᵈ + … + b_d`.
#[derive(Debug, Clone)]
pub struct RobustPolynomial {
    coefficients: DVector<f64>,
    /// Inverse of the weighted normal matrix `(XᵀWX)⁻¹`.
    inverse_normal: DMatrix<f64>,
    sigma: f64,
    residual_degrees_of_freedom: usize,
    degree: usize,
}

/// Reasons a robust fit is impossible.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RobustFitError {
    /// Too few points for the requested degree.
    #[error("a degree {degree} polynomial needs at least {needed} points, got {got}")]
    TooFewPoints {
        /// Polynomial degree.
        degree: usize,
        /// Number of coefficients, the minimum point count.
        needed: usize,
        /// Points supplied.
        got: usize,
    },
    /// The weighted design matrix is singular.
    #[error("the weighted design matrix is singular")]
    Singular,
}

impl RobustPolynomial {
    /// Fits a polynomial of `degree` by bisquare iteratively reweighted least squares.
    ///
    /// With exactly as many points as coefficients the fit interpolates and its prediction
    /// interval is undefined (`NaN`), so it flags nothing.
    ///
    /// # Errors
    /// Fails with fewer points than coefficients or a singular design.
    pub fn fit(order: &[f64], values: &[f64], degree: usize) -> Result<Self, RobustFitError> {
        let pairs: Vec<(f64, f64)> = order
            .iter()
            .copied()
            .zip(values.iter().copied())
            .filter(|(site, value)| site.is_finite() && value.is_finite())
            .collect();
        let parameters = degree + 1;
        if pairs.len() < parameters {
            return Err(RobustFitError::TooFewPoints {
                degree,
                needed: parameters,
                got: pairs.len(),
            });
        }
        let point_count = pairs.len();
        let design = DMatrix::from_fn(point_count, parameters, |row, column| {
            pairs[row].0.powi(power(degree - column))
        });
        let response = DVector::from_iterator(point_count, pairs.iter().map(|pair| pair.1));
        let (mut coefficients, leverage) =
            ordinary_least_squares(&design, &response).ok_or(RobustFitError::Singular)?;
        let mut weights = DVector::from_element(point_count, 1.0);
        for _ in 0..MAX_ITERATIONS {
            let residuals = &response - &design * &coefficients;
            let adjusted: Vec<f64> = residuals
                .iter()
                .zip(&leverage)
                .map(|(residual, leverage)| residual / (1.0 - leverage.min(0.9999)).sqrt())
                .collect();
            let scale = mad_sigma(&adjusted, parameters);
            if scale <= 0.0 || !scale.is_finite() {
                break;
            }
            for (weight, value) in weights.iter_mut().zip(&adjusted) {
                let scaled = value / (TUNING * scale);
                *weight = if scaled.abs() < 1.0 {
                    (1.0 - scaled * scaled).powi(2)
                } else {
                    0.0
                };
            }
            let updated = weighted_least_squares(&design, &response, &weights)
                .ok_or(RobustFitError::Singular)?;
            let change = (&updated - &coefficients).amax();
            let size = updated.amax().max(coefficients.amax());
            coefficients = updated;
            if change <= 1e-6 * size.max(f64::EPSILON) {
                break;
            }
        }
        let residuals = &response - &design * &coefficients;
        let residual_degrees_of_freedom = point_count - parameters;
        let effective = (weights.sum() - numeric::count(parameters)).max(1.0);
        let sigma = (residuals
            .iter()
            .zip(weights.iter())
            .map(|(residual, weight)| weight * residual * residual)
            .sum::<f64>()
            / effective)
            .sqrt();
        let weighted_design = DMatrix::from_fn(point_count, parameters, |row, column| {
            design[(row, column)] * weights[row].sqrt()
        });
        let inverse_normal = (weighted_design.transpose() * &weighted_design)
            .try_inverse()
            .ok_or(RobustFitError::Singular)?;
        Ok(Self {
            coefficients,
            inverse_normal,
            sigma,
            residual_degrees_of_freedom,
            degree,
        })
    }

    /// Predicted value at `order`.
    #[must_use]
    pub fn predict(&self, order: f64) -> f64 {
        self.row(order).dot(&self.coefficients)
    }

    /// Non-simultaneous prediction interval for a new observation at `order` with confidence `level`.
    #[must_use]
    pub fn observation_interval(&self, order: f64, level: f64) -> (f64, f64) {
        let row = self.row(order);
        let leverage = (row.transpose() * &self.inverse_normal * &row)[(0, 0)];
        let variance = self.sigma * self.sigma * (1.0 + leverage);
        let critical = StudentsT::new(0.0, 1.0, numeric::count(self.residual_degrees_of_freedom))
            .map_or(f64::NAN, |distribution| {
                distribution.inverse_cdf(f64::midpoint(1.0, level))
            });
        let centre = self.predict(order);
        let half_width = critical * variance.sqrt();
        (centre - half_width, centre + half_width)
    }

    fn row(&self, order: f64) -> DVector<f64> {
        DVector::from_fn(self.degree + 1, |column, _| {
            order.powi(power(self.degree - column))
        })
    }
}

fn power(exponent: usize) -> i32 {
    i32::try_from(exponent).unwrap_or(i32::MAX)
}

fn singular(upper_triangular: &DMatrix<f64>) -> bool {
    upper_triangular
        .diagonal()
        .iter()
        .any(|value| value.abs() < 1e-12 * upper_triangular.amax().max(1.0))
}

/// Unweighted fit and leverages from one QR factorisation, which consumes its own copy of the design.
fn ordinary_least_squares(
    design: &DMatrix<f64>,
    response: &DVector<f64>,
) -> Option<(DVector<f64>, Vec<f64>)> {
    let factorization = DMatrix::from_fn(design.nrows(), design.ncols(), |row, column| {
        design[(row, column)]
    })
    .qr();
    let upper_triangular = factorization.r();
    if singular(&upper_triangular) {
        return None;
    }
    let orthogonal = factorization.q();
    let coefficients =
        upper_triangular.solve_upper_triangular(&(orthogonal.transpose() * response))?;
    Some((
        coefficients,
        orthogonal
            .row_iter()
            .map(|row| row.norm_squared())
            .collect(),
    ))
}

fn weighted_least_squares(
    design: &DMatrix<f64>,
    response: &DVector<f64>,
    weights: &DVector<f64>,
) -> Option<DVector<f64>> {
    let scaled_design = DMatrix::from_fn(design.nrows(), design.ncols(), |row, column| {
        design[(row, column)] * weights[row].sqrt()
    });
    let scaled_response =
        DVector::from_fn(response.len(), |row, _| response[row] * weights[row].sqrt());
    let factorization = scaled_design.qr();
    let upper_triangular = factorization.r();
    if singular(&upper_triangular) {
        return None;
    }
    upper_triangular.solve_upper_triangular(&(factorization.q().transpose() * scaled_response))
}

/// `median(|r|)` after dropping the `parameters - 1` smallest absolute values, divided by 0.6745.
fn mad_sigma(residuals: &[f64], parameters: usize) -> f64 {
    let mut magnitudes: Vec<f64> = residuals.iter().map(|value| value.abs()).collect();
    magnitudes.sort_by(f64::total_cmp);
    let start = (parameters - 1).min(magnitudes.len().saturating_sub(1));
    numeric::median_omitnan(&magnitudes[start..]) / 0.6745
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_a_line_despite_an_outlier() {
        let order: Vec<f64> = (1..=12).map(numeric::count).collect();
        let mut values: Vec<f64> = order.iter().map(|value| 2.0 + 0.5 * value).collect();
        values[5] += 40.0;
        let model = RobustPolynomial::fit(&order, &values, 1).unwrap();
        assert!((model.predict(3.0) - 3.5).abs() < 1e-6);
        let (low, high) = model.observation_interval(6.0, 0.95);
        assert!(values[5] > high && low < 5.0);
    }

    #[test]
    fn rejects_too_few_points() {
        assert!(RobustPolynomial::fit(&[1.0], &[1.0], 1).is_err());
        let exact = RobustPolynomial::fit(&[1.0, 2.0], &[1.0, 3.0], 1).unwrap();
        assert!((exact.predict(3.0) - 5.0).abs() < 1e-12);
        assert!(exact.observation_interval(3.0, 0.95).0.is_nan());
    }
}
