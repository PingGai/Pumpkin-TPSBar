//! Pure metric sanitization, `BossBar` progress math, and severity classification.

use crate::config::{BarMetric, Config, MsptThresholds, PingThresholds, TpsThresholds};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Green,
    Yellow,
    Gold,
    Red,
}

pub fn displayed_tps(raw_tps: f64, target_tps: f64) -> f64 {
    if !target_tps.is_finite() || target_tps <= 0.0 || raw_tps.is_nan() || raw_tps <= 0.0 {
        return 0.0;
    }
    if raw_tps.is_infinite() {
        return target_tps;
    }
    raw_tps.clamp(0.0, target_tps)
}

pub fn displayed_mspt(raw_mspt: f64) -> f64 {
    if !raw_mspt.is_finite() || raw_mspt <= 0.0 {
        return 0.0;
    }
    raw_mspt
}

pub fn bar_progress(metric: BarMetric, tps: f64, mspt: f64, ping: u32, config: &Config) -> f32 {
    let (value, full) = match metric {
        BarMetric::Mspt => (mspt, config.bar.mspt_full),
        BarMetric::Tps => (tps, config.target_tps),
        BarMetric::Ping => (f64::from(ping), config.bar.ping_full),
    };
    if !value.is_finite() || value <= 0.0 || !full.is_finite() || full <= 0.0 {
        return 0.0;
    }
    let clamped = (value / full).clamp(0.0, 1.0);
    // BossBar protocol expects f32 in [0.0, 1.0]; value is already clamped.
    #[allow(clippy::cast_possible_truncation)]
    let progress = clamped as f32;
    progress
}

pub fn mspt_severity(mspt: f64, thresholds: MsptThresholds) -> Severity {
    if !mspt.is_finite() || mspt < 0.0 {
        return Severity::Red;
    }
    if mspt < thresholds.green {
        Severity::Green
    } else if mspt < thresholds.yellow {
        Severity::Yellow
    } else if mspt < thresholds.gold {
        Severity::Gold
    } else {
        Severity::Red
    }
}

pub fn tps_severity(tps: f64, thresholds: TpsThresholds) -> Severity {
    if !tps.is_finite() || tps < 0.0 {
        return Severity::Red;
    }
    if tps < thresholds.red {
        Severity::Red
    } else if tps < thresholds.gold {
        Severity::Gold
    } else if tps < thresholds.yellow {
        Severity::Yellow
    } else {
        Severity::Green
    }
}

pub fn ping_severity(ping: u32, thresholds: PingThresholds) -> Severity {
    if ping <= thresholds.green {
        Severity::Green
    } else if ping <= thresholds.yellow {
        Severity::Yellow
    } else if ping <= thresholds.gold {
        Severity::Gold
    } else {
        Severity::Red
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Severity, bar_progress, displayed_mspt, displayed_tps, mspt_severity, ping_severity,
        tps_severity,
    };
    use crate::config::{BarMetric, Config, MsptThresholds, PingThresholds, TpsThresholds};

    #[test]
    fn tps_is_capped_at_configured_target() {
        assert!((displayed_tps(52.0, 20.0) - 20.0).abs() < f64::EPSILON);
        assert!((displayed_tps(12.5, 20.0) - 12.5).abs() < f64::EPSILON);
        assert!((displayed_tps(f64::INFINITY, 20.0) - 20.0).abs() < f64::EPSILON);
        assert!(displayed_tps(f64::NAN, 20.0).abs() < f64::EPSILON);
    }

    #[test]
    fn mspt_is_sanitized_for_display() {
        assert!((displayed_mspt(12.34) - 12.34).abs() < f64::EPSILON);
        let zero = displayed_mspt(-0.0);
        assert!(zero.abs() < f64::EPSILON && !zero.is_sign_negative());
        assert!(displayed_mspt(-5.0).abs() < f64::EPSILON);
        assert!(displayed_mspt(f64::NAN).abs() < f64::EPSILON);
        assert!(displayed_mspt(f64::INFINITY).abs() < f64::EPSILON);
    }

    #[test]
    fn progress_uses_selected_metric_and_is_bounded() {
        let config = Config::default();
        assert!((bar_progress(BarMetric::Mspt, 20.0, 25.0, 0, &config) - 0.5).abs() < f32::EPSILON);
        assert!((bar_progress(BarMetric::Mspt, 20.0, 50.0, 0, &config) - 1.0).abs() < f32::EPSILON);
        assert!((bar_progress(BarMetric::Mspt, 20.0, 80.0, 0, &config) - 1.0).abs() < f32::EPSILON);
        assert!((bar_progress(BarMetric::Tps, 20.0, 0.0, 0, &config) - 1.0).abs() < f32::EPSILON);
        assert!((bar_progress(BarMetric::Tps, 10.0, 0.0, 0, &config) - 0.5).abs() < f32::EPSILON);
        assert!(
            (bar_progress(BarMetric::Ping, 20.0, 0.0, 100, &config) - 0.5).abs() < f32::EPSILON
        );
    }

    #[test]
    fn progress_normalizes_negative_zero_and_non_finite_values() {
        let config = Config::default();
        for mspt in [-0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let progress = bar_progress(BarMetric::Mspt, 20.0, mspt, 0, &config);
            assert_eq!(progress.to_bits(), 0.0_f32.to_bits());
            assert!(!progress.is_sign_negative());
        }
        let neg_zero_tps = bar_progress(BarMetric::Tps, -0.0, 0.0, 0, &config);
        assert_eq!(neg_zero_tps.to_bits(), 0.0_f32.to_bits());

        for bad_full in [0.0, -10.0, f64::NAN] {
            let mut bad_cfg = Config::default();
            bad_cfg.bar.mspt_full = bad_full;
            let progress = bar_progress(BarMetric::Mspt, 20.0, 25.0, 0, &bad_cfg);
            assert_eq!(progress.to_bits(), 0.0_f32.to_bits());
        }
    }

    #[test]
    fn severity_handles_edges_and_non_finite_or_extreme_values() {
        let mspt = MsptThresholds::default();
        assert_eq!(mspt_severity(0.0, mspt), Severity::Green);
        assert_eq!(mspt_severity(49.999, mspt), Severity::Yellow);
        assert_eq!(mspt_severity(79.999, mspt), Severity::Gold);
        assert_eq!(mspt_severity(-1.0, mspt), Severity::Red);
        assert_eq!(mspt_severity(f64::NAN, mspt), Severity::Red);
        assert_eq!(mspt_severity(f64::INFINITY, mspt), Severity::Red);

        let tps = TpsThresholds::default();
        assert_eq!(tps_severity(0.0, tps), Severity::Red);
        assert_eq!(tps_severity(16.999, tps), Severity::Gold);
        assert_eq!(tps_severity(18.999, tps), Severity::Yellow);
        assert_eq!(tps_severity(-1.0, tps), Severity::Red);
        assert_eq!(tps_severity(f64::NAN, tps), Severity::Red);
        assert_eq!(tps_severity(f64::INFINITY, tps), Severity::Red);

        let ping = PingThresholds::default();
        assert_eq!(ping_severity(0, ping), Severity::Green);
        assert_eq!(ping_severity(120, ping), Severity::Yellow);
        assert_eq!(ping_severity(200, ping), Severity::Gold);
        assert_eq!(ping_severity(u32::MAX, ping), Severity::Red);
    }

    #[test]
    fn mspt_boundaries_match_configuration() {
        let thresholds = MsptThresholds::default();
        assert_eq!(mspt_severity(34.999, thresholds), Severity::Green);
        assert_eq!(mspt_severity(35.0, thresholds), Severity::Yellow);
        assert_eq!(mspt_severity(50.0, thresholds), Severity::Gold);
        assert_eq!(mspt_severity(80.0, thresholds), Severity::Red);
    }

    #[test]
    fn tps_boundaries_match_configuration() {
        let thresholds = TpsThresholds::default();
        assert_eq!(tps_severity(11.999, thresholds), Severity::Red);
        assert_eq!(tps_severity(12.0, thresholds), Severity::Gold);
        assert_eq!(tps_severity(17.0, thresholds), Severity::Yellow);
        assert_eq!(tps_severity(19.0, thresholds), Severity::Green);
    }

    #[test]
    fn ping_boundaries_match_configuration() {
        let thresholds = PingThresholds::default();
        assert_eq!(ping_severity(60, thresholds), Severity::Green);
        assert_eq!(ping_severity(61, thresholds), Severity::Yellow);
        assert_eq!(ping_severity(121, thresholds), Severity::Gold);
        assert_eq!(ping_severity(201, thresholds), Severity::Red);
    }
}
