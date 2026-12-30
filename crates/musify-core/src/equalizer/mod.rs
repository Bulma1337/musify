//! The equalizer: presets, what the page's controls do to the settings, and the geometry of the
//! response curve.
//!
//! The curve itself is computed by the engine (`musify_audio::dsp`), so what is drawn is what is
//! heard. Only what the engine does not offer lives here: converting a graphic setting between its
//! band layouts and into parametric filters.

pub mod actions;
pub mod geometry;
pub mod presets;
pub mod presets_io;

use musify_audio::api::{
    BassEnhancerConfig, DspConfig, EngineCommand, EqConfig, EqResponse, FilterKind, GraphicBands,
    ParametricFilter,
};
use musify_audio::dsp::biquad::{Coeffs, MAX_FREQ_RATIO, phi};
use musify_audio::dsp::{CENTER_WEIGHT, EDGE_Q_FACTOR, POINTS_PER_INTERVAL, Q_SCALE};

/// Frequency range of the curve and of the filter points.
pub const F_MIN: f64 = 20.0;
pub const F_MAX: f64 = 20_000.0;
pub const MAX_PARAMETRIC_FILTERS: usize = 16;
/// Graphic sliders are limited to this on the page (the engine accepts ±24 dB).
pub const SLIDER_RANGE_DB: f64 = 12.0;
/// Range of the preamp slider.
pub const PREAMP_RANGE_DB: f64 = 20.0;
/// Points of the drawn response curve.
pub const RESPONSE_POINTS: usize = 256;

/// Rate the graphic curve is converted to parametric filters at. Fixed, so that switching modes
/// gives the same filters whatever device happens to be in use.
const FIT_SAMPLE_RATE: f64 = 48_000.0;

/// One decimal, halves upwards like Musify 1.x rounded, so that both produce the same values.
pub(crate) fn round1(value: f64) -> f64 {
    (value * 10.0 + 0.5).floor() / 10.0
}

/// Response for drawing the curve, including the bass enhancer's shelf when that is on. The EQ is
/// always computed as if it were on, so the curve stays visible while it is off.
pub fn curve_response(eq: &EqConfig, bass: &BassEnhancerConfig, sample_rate: u32) -> EqResponse {
    let config = DspConfig {
        eq: EqConfig {
            enabled: true,
            ..eq.clone()
        },
        bass: *bass,
        ..DspConfig::default()
    };
    musify_audio::dsp::dsp_response(&config, sample_rate, RESPONSE_POINTS)
}

/// The engine computes the spectrum only while somebody shows it: the first listener switches it
/// on, the last one switches it off. The returned command goes to the engine.
#[derive(Debug, Default)]
pub struct SpectrumDemand {
    listeners: usize,
}

impl SpectrumDemand {
    pub fn listen(&mut self) -> Option<EngineCommand> {
        self.listeners += 1;
        (self.listeners == 1).then_some(EngineCommand::SetSpectrum { enabled: true })
    }

    pub fn stop(&mut self) -> Option<EngineCommand> {
        if self.listeners == 0 {
            return None;
        }
        self.listeners -= 1;
        (self.listeners == 0).then_some(EngineCommand::SetSpectrum { enabled: false })
    }
}

/// Converts slider values between the 10- and 31-band layouts by interpolating on log frequency.
/// Outside the source range the edge value is held. Values are rounded to 0.1 dB.
pub fn resample_graphic_gains(gains_db: &[f64], from: GraphicBands, to: GraphicBands) -> Vec<f64> {
    if from == to {
        return gains_db.to_vec();
    }
    let src: Vec<f64> = from.center_frequencies().iter().map(|f| f.log2()).collect();
    let values: Vec<f64> = (0..src.len())
        .map(|i| gains_db.get(i).copied().unwrap_or(0.0))
        .collect();
    let last = src.len() - 1;
    to.center_frequencies()
        .iter()
        .map(|f| {
            let x = f.log2();
            let v = if x <= src[0] {
                values[0]
            } else if x >= src[last] {
                values[last]
            } else {
                let mut i = 0;
                while i + 2 < src.len() && src[i + 1] < x {
                    i += 1;
                }
                let t = (x - src[i]) / (src[i + 1] - src[i]);
                values[i] + t * (values[i + 1] - values[i])
            };
            round1(v)
        })
        .collect()
}

// --- Parametric fit ------------------------------------------------------------------------------
//
// The same least-squares fit the engine uses for its graphic EQ (`dsp/eq/graphic.rs`), but with one
// ordinary (RBJ) peaking filter per band: what a parametric EQ needs to sound like the sliders.

const MAX_SLIDER_DB: f64 = 24.0;
const MAX_SOLVED_GAIN_DB: f64 = 36.0;
const MAX_ITERATIONS: usize = 30;
const MAX_DAMPING_TRIES: usize = 8;
const STEP_TOLERANCE_DB: f64 = 1e-6;
const JACOBIAN_STEP_DB: f64 = 1e-3;
const LAMBDA_START: f64 = 1e-3;
const LAMBDA_MIN: f64 = 1e-9;
const RIDGE: f64 = 1e-12;

struct FitPoint {
    freq_hz: f64,
    target_db: f64,
    weight: f64,
}

/// One peaking filter per band center, fitted to the slider curve. Gains are not rounded.
pub fn fit_parametric_to_graphic(bands: GraphicBands, gains_db: &[f64]) -> Vec<ParametricFilter> {
    let (centers, targets): (Vec<f64>, Vec<f64>) = bands
        .center_frequencies()
        .iter()
        .enumerate()
        .filter(|&(_, &f)| f <= MAX_FREQ_RATIO * FIT_SAMPLE_RATE)
        .map(|(i, &f)| {
            let s = gains_db.get(i).copied().filter(|g| g.is_finite());
            (f, s.unwrap_or(0.0).clamp(-MAX_SLIDER_DB, MAX_SLIDER_DB))
        })
        .unzip();
    let layout = center_layout(&centers);
    let gains = if targets.iter().all(|&t| t == 0.0) {
        vec![0.0; layout.len()]
    } else {
        solve_gains(&layout, &fit_points(&centers, &targets))
    };
    layout
        .iter()
        .zip(gains)
        .map(|(&(freq_hz, q), gain_db)| ParametricFilter {
            enabled: true,
            kind: FilterKind::Peaking,
            freq_hz,
            gain_db,
            q,
        })
        .collect()
}

/// `(frequency, Q)` per band center: Q follows the spacing to the neighbours, the outermost two
/// are a little narrower.
fn center_layout(centers: &[f64]) -> Vec<(f64, f64)> {
    let last = centers.len().saturating_sub(1);
    (0..centers.len())
        .map(|k| {
            let left = (k > 0).then(|| (centers[k] / centers[k - 1]).log2());
            let right = (k < last).then(|| (centers[k + 1] / centers[k]).log2());
            let spacing = match (left, right) {
                (Some(l), Some(r)) => 0.5 * (l + r),
                (Some(d), None) | (None, Some(d)) => d,
                (None, None) => 0.5,
            };
            let edge = if last > 0 && (k == 0 || k == last) {
                EDGE_Q_FACTOR
            } else {
                1.0
            };
            (centers[k], edge * Q_SCALE / spacing)
        })
        .collect()
}

/// Every center plus some log-spaced points per interval, targets interpolated on log frequency.
fn fit_points(centers: &[f64], targets: &[f64]) -> Vec<FitPoint> {
    let mut points = Vec::with_capacity(centers.len() * (POINTS_PER_INTERVAL + 1));
    for (i, (&f, &t)) in centers.iter().zip(targets).enumerate() {
        points.push(FitPoint {
            freq_hz: f,
            target_db: t,
            weight: CENTER_WEIGHT,
        });
        if let (Some(&f1), Some(&t1)) = (centers.get(i + 1), targets.get(i + 1)) {
            for j in 1..=POINTS_PER_INTERVAL {
                let u = j as f64 / (POINTS_PER_INTERVAL + 1) as f64;
                points.push(FitPoint {
                    freq_hz: f * (f1 / f).powf(u),
                    target_db: t + u * (t1 - t),
                    weight: 1.0,
                });
            }
        }
    }
    points
}

fn peaking(freq_hz: f64, gain_db: f64, q: f64) -> Coeffs {
    Coeffs::design(FilterKind::Peaking, freq_hz, gain_db, q, FIT_SAMPLE_RATE)
}

fn db_sq(x: f64) -> f64 {
    10.0 * x.log10()
}

/// Summed dB response of all filters at the points.
fn responses(layout: &[(f64, f64)], gains: &[f64], phis: &[f64], out: &mut [f64]) {
    out.fill(0.0);
    for (&(f, q), &g) in layout.iter().zip(gains) {
        if g == 0.0 {
            continue;
        }
        let c = peaking(f, g, q);
        for (o, &p) in out.iter_mut().zip(phis) {
            *o += db_sq(c.magnitude_sq_phi(p));
        }
    }
}

fn cost(points: &[FitPoint], resp: &[f64]) -> f64 {
    points
        .iter()
        .zip(resp)
        .map(|(p, r)| {
            let e = p.weight * (p.target_db - r);
            e * e
        })
        .sum()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Levenberg–Marquardt for the gains with the smallest weighted squared dB error.
fn solve_gains(layout: &[(f64, f64)], points: &[FitPoint]) -> Vec<f64> {
    let n = layout.len();
    let m = points.len();
    let phis: Vec<f64> = points
        .iter()
        .map(|p| phi(p.freq_hz, FIT_SAMPLE_RATE))
        .collect();
    let mut g = vec![0.0; n];
    let mut resp = vec![0.0; m];
    responses(layout, &g, &phis, &mut resp);
    let mut current = cost(points, &resp);
    // Weighted Jacobian, one column of `m` values per filter.
    let mut jac = vec![0.0; n * m];
    let mut wr = vec![0.0; m];
    let mut jtj = vec![0.0; n * n];
    let mut jtr = vec![0.0; n];
    let mut trial = vec![0.0; n];
    let mut trial_resp = vec![0.0; m];
    let mut lambda = LAMBDA_START;
    for _ in 0..MAX_ITERATIONS {
        for (k, &(f, q)) in layout.iter().enumerate() {
            let c0 = peaking(f, g[k], q);
            let c1 = peaking(f, g[k] + JACOBIAN_STEP_DB, q);
            let column = &mut jac[k * m..(k + 1) * m];
            for ((jv, &p), point) in column.iter_mut().zip(&phis).zip(points) {
                let ratio = c1.magnitude_sq_phi(p) / c0.magnitude_sq_phi(p);
                *jv = point.weight * db_sq(ratio) / JACOBIAN_STEP_DB;
            }
        }
        for ((w, p), r) in wr.iter_mut().zip(points).zip(&resp) {
            *w = p.weight * (p.target_db - r);
        }
        for a in 0..n {
            let ca = &jac[a * m..(a + 1) * m];
            jtr[a] = dot(ca, &wr);
            for b in a..n {
                let v = dot(ca, &jac[b * m..(b + 1) * m]);
                jtj[a * n + b] = v;
                jtj[b * n + a] = v;
            }
        }
        let mut step = None;
        for _ in 0..MAX_DAMPING_TRIES {
            let mut lhs = jtj.clone();
            for i in 0..n {
                lhs[i * n + i] += lambda * jtj[i * n + i] + RIDGE;
            }
            let Some(delta) = solve_linear(&mut lhs, &mut jtr.clone(), n) else {
                break;
            };
            for ((t, &gk), d) in trial.iter_mut().zip(&g).zip(delta) {
                *t = (gk + d).clamp(-MAX_SOLVED_GAIN_DB, MAX_SOLVED_GAIN_DB);
            }
            responses(layout, &trial, &phis, &mut trial_resp);
            let c = cost(points, &trial_resp);
            if c <= current {
                let max_step = trial
                    .iter()
                    .zip(&g)
                    .map(|(t, gk)| (t - gk).abs())
                    .fold(0.0, f64::max);
                g.copy_from_slice(&trial);
                resp.copy_from_slice(&trial_resp);
                current = c;
                lambda = (lambda * 0.1).max(LAMBDA_MIN);
                step = Some(max_step);
                break;
            }
            lambda *= 10.0;
        }
        match step {
            Some(s) if s >= STEP_TOLERANCE_DB => {}
            _ => break,
        }
    }
    g
}

/// Solves `A x = b` (row-major `n×n`) by Gaussian elimination with partial pivoting; destroys the
/// inputs. `None` if singular.
fn solve_linear(a: &mut [f64], b: &mut [f64], n: usize) -> Option<Vec<f64>> {
    for col in 0..n {
        let mut piv = col;
        for row in col + 1..n {
            if a[row * n + col].abs() > a[piv * n + col].abs() {
                piv = row;
            }
        }
        if a[piv * n + col].abs() < 1e-300 {
            return None;
        }
        if piv != col {
            for k in 0..n {
                a.swap(piv * n + k, col * n + k);
            }
            b.swap(piv, col);
        }
        let d = a[col * n + col];
        for row in col + 1..n {
            let f = a[row * n + col] / d;
            if f != 0.0 {
                for k in col..n {
                    a[row * n + k] -= f * a[col * n + k];
                }
                b[row] -= f * b[col];
            }
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in row + 1..n {
            s -= a[row * n + k] * x[k];
        }
        x[row] = s / a[row * n + row];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musify_audio::api::EqMode;

    const TEN: GraphicBands = GraphicBands::Ten;
    const THIRTY_ONE: GraphicBands = GraphicBands::ThirtyOne;

    fn at(gains: &[f64], freq: f64) -> f64 {
        let i = THIRTY_ONE
            .center_frequencies()
            .iter()
            .position(|&f| f == freq)
            .unwrap();
        gains[i]
    }

    #[test]
    fn keeps_the_octave_values_when_going_ten_to_thirty_one_and_back() {
        let ten = [4.0, 3.0, 1.5, 0.0, -2.0, -2.0, 0.0, 2.0, 5.0, 6.0];
        let thirty = resample_graphic_gains(&ten, TEN, THIRTY_ONE);
        assert_eq!(resample_graphic_gains(&thirty, THIRTY_ONE, TEN), ten);
    }

    #[test]
    fn interpolates_on_log_frequency_and_holds_the_edges() {
        let mut ten = [0.0; 10];
        ten[5] = 10.0; // +10 dB at 1 kHz only
        let thirty = resample_graphic_gains(&ten, TEN, THIRTY_ONE);
        assert_eq!(thirty.len(), 31);
        assert_eq!(at(&thirty, 1000.0), 10.0);
        assert!((at(&thirty, 1250.0) - 10.0 * (1.0 - 1.25f64.log2())).abs() < 0.05);
        assert_eq!(at(&thirty, 500.0), 0.0);

        let edges = [6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -6.0];
        let thirty = resample_graphic_gains(&edges, TEN, THIRTY_ONE);
        assert_eq!((thirty[0], thirty[1], thirty[30]), (6.0, 6.0, -6.0));
    }

    #[test]
    fn the_same_layout_is_a_copy() {
        let gains = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        assert_eq!(resample_graphic_gains(&gains, TEN, TEN), gains);
    }

    #[test]
    fn fits_one_ordinary_peaking_filter_per_band() {
        let gains = [5.0, 4.0, 2.5, 1.0, -1.0, -1.5, 0.5, 2.5, 3.5, 4.0];
        let filters = fit_parametric_to_graphic(TEN, &gains);
        assert_eq!(filters.len(), 10);
        let sum = |f: f64| {
            filters
                .iter()
                .map(|p| peaking(p.freq_hz, p.gain_db, p.q).magnitude_db(f, FIT_SAMPLE_RATE))
                .sum::<f64>()
        };
        for (&f, &g) in TEN.center_frequencies().iter().zip(&gains).take(9) {
            assert!(
                (sum(f) - g).abs() < 1.0,
                "{f} Hz: {} instead of {g}",
                sum(f)
            );
        }
    }

    #[test]
    fn the_curve_is_drawn_as_if_the_eq_were_on() {
        let eq = EqConfig {
            enabled: false,
            preamp_db: 0.0,
            auto_headroom: true,
            mode: EqMode::Graphic {
                bands: TEN,
                gains_db: vec![0.0, 0.0, 0.0, 0.0, 0.0, 6.0, 0.0, 0.0, 0.0, 0.0],
            },
        };
        let response = curve_response(&eq, &BassEnhancerConfig::default(), 48_000);
        assert_eq!(response.frequencies.len(), RESPONSE_POINTS);
        assert!(response.effective_preamp_db < -5.0 && response.effective_preamp_db > -7.0);
    }

    #[test]
    fn the_analyzer_runs_only_while_someone_listens() {
        let on = Some(EngineCommand::SetSpectrum { enabled: true });
        let off = Some(EngineCommand::SetSpectrum { enabled: false });
        let mut demand = SpectrumDemand::default();
        assert_eq!(demand.listen(), on);
        assert_eq!(demand.listen(), None);
        assert_eq!(demand.stop(), None);
        assert_eq!(demand.stop(), off);
        assert_eq!(demand.stop(), None);
        assert_eq!(demand.listen(), on);
    }
}
