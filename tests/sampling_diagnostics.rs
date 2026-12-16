use tileink::scene3d::sampling::{SamplingError, diagnostics::*};
#[test]
fn separates_bias_motion_and_periodic_error() -> Result<(), SamplingError> {
    assert!(ErrorStats::measure(&[f32::NAN], &[0.]).is_err());
    let scores = ErrorStats::measure(&[1., -1.], &[0., 0.])?;
    assert_eq!((scores.bias, scores.variance, scores.rmse), (0., 1., 1.));
    assert_eq!(flicker(&[1., 2., 3.], &[7., 1., 2.], 3, 1)?, 0.);
    assert!(flicker(&[0.], &[0.], 1, 1).is_err());
    assert!(spectrum(&[0.; 9]).is_err());
    let high: Vec<_> = (0..256)
        .map(|i| if i % 2 == 0 { 1. } else { -1. })
        .collect();
    let s = spectrum(&high)?;
    assert_eq!((s.low_fraction, s.peak_fraction), (0., 1.));
    let low: Vec<_> = (0..256)
        .map(|i| (std::f32::consts::TAU * i as f32 / 16.).cos())
        .collect();
    assert!(spectrum(&low)?.low_fraction > 0.999);
    Ok(())
}
#[test]
fn midpoint_quadrature_checks_analytic_answers() {
    for y in 0..5 {
        let p = [13, y];
        let mut sum = 0.;
        for i in 0..512 {
            for j in 0..512 {
                sum += f64::from(signal(
                    p,
                    14,
                    [(i as f32 + 0.5) / 512., (j as f32 + 0.5) / 512.],
                ));
            }
        }
        assert!((sum / 262_144. - f64::from(reference(p, 14))).abs() < 0.001);
    }
}
