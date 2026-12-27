//! `BossBar` display snapshot, color mapping, and locale-independent title rendering.

use pumpkin_plugin_api::{
    boss_bar::BossBarColor,
    text::{NamedColor, TextComponent},
};

use crate::{
    config::{BarMetric, Config},
    metrics::{
        Severity, bar_progress, displayed_mspt, displayed_tps, mspt_severity, ping_severity,
        tps_severity,
    },
};

// Universal technical notation keeps the BossBar concise and BiDi-safe in every locale.
const LABEL_TPS: &str = "TPS: ";
const LABEL_MSPT: &str = "  MSPT: ";
const LABEL_PING: &str = "  PING: ";
const LABEL_MS: &str = " ms";

/// Comparable `BossBar` color subset used by `TPSBar` (`BossBarColor` in WIT lacks `PartialEq`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarColor {
    Green,
    Yellow,
    Red,
}

impl BarColor {
    pub const fn to_bossbar_color(self) -> BossBarColor {
        match self {
            Self::Green => BossBarColor::Green,
            Self::Yellow => BossBarColor::Yellow,
            Self::Red => BossBarColor::Red,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleRenderKey {
    centi_tps: u64,
    tps_severity: Severity,
    centi_mspt: u64,
    bar_severity: Severity,
    ping: u32,
    ping_severity: Severity,
}

pub struct DisplaySnapshot {
    pub progress: f32,
    bar_severity: Severity,
    centi_tps: u64,
    centi_mspt: u64,
    ping: u32,
    tps_severity: Severity,
    ping_severity: Severity,
}

impl DisplaySnapshot {
    pub fn new(raw_tps: f64, mspt: f64, ping: u32, config: &Config, metric: BarMetric) -> Self {
        let tps = displayed_tps(raw_tps, config.target_tps);
        let sanitized_mspt = displayed_mspt(mspt);
        let bar_severity = mspt_severity(mspt, config.thresholds.mspt);
        Self {
            centi_tps: centi_value(tps),
            centi_mspt: centi_value(sanitized_mspt),
            ping,
            progress: bar_progress(metric, tps, mspt, ping, config),
            bar_severity,
            tps_severity: tps_severity(tps, config.thresholds.tps),
            ping_severity: ping_severity(ping, config.thresholds.ping),
        }
    }

    pub const fn bar_color(&self) -> BarColor {
        match self.bar_severity {
            Severity::Green => BarColor::Green,
            Severity::Yellow | Severity::Gold => BarColor::Yellow,
            Severity::Red => BarColor::Red,
        }
    }

    pub const fn title_key(&self) -> TitleRenderKey {
        TitleRenderKey {
            centi_tps: self.centi_tps,
            tps_severity: self.tps_severity,
            centi_mspt: self.centi_mspt,
            bar_severity: self.bar_severity,
            ping: self.ping,
            ping_severity: self.ping_severity,
        }
    }

    pub fn title(&self) -> TextComponent {
        gray_text(LABEL_TPS)
            .add_child(colored_text(
                &format_centi(self.centi_tps),
                self.tps_severity,
            ))
            .add_child(gray_text(LABEL_MSPT))
            .add_child(colored_text(
                &format_centi(self.centi_mspt),
                self.bar_severity,
            ))
            .add_child(gray_text(LABEL_MS))
            .add_child(gray_text(LABEL_PING))
            .add_child(colored_text(&self.ping.to_string(), self.ping_severity))
            .add_child(gray_text(LABEL_MS))
    }
}

fn centi_value(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let scaled = (value * 100.0).round_ties_even();
    // Non-negative finite display values quantized to 0.01; saturates at u64::MAX.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let centi = scaled as u64;
    centi
}

fn format_centi(centi: u64) -> String {
    format!("{}.{:02}", centi / 100, centi % 100)
}

fn gray_text(text: &str) -> TextComponent {
    TextComponent::text(text).color_named(NamedColor::Gray)
}

fn colored_text(text: &str, severity: Severity) -> TextComponent {
    TextComponent::text(text).color_named(match severity {
        Severity::Green => NamedColor::Green,
        Severity::Yellow => NamedColor::Yellow,
        Severity::Gold => NamedColor::Gold,
        Severity::Red => NamedColor::Red,
    })
}

#[cfg(test)]
mod tests {
    use super::{BarColor, DisplaySnapshot, format_centi};
    use crate::config::{BarMetric, Config};

    #[test]
    fn title_key_matches_equivalent_samples_and_detects_changes() {
        let config = Config::default();
        let a = DisplaySnapshot::new(20.0, 19.241, 15, &config, BarMetric::Mspt);
        let b = DisplaySnapshot::new(25.0, 19.244, 15, &config, BarMetric::Mspt);
        assert_eq!(a.title_key(), b.title_key());
        assert_eq!(a.bar_color(), BarColor::Green);

        let different_ping = DisplaySnapshot::new(20.0, 19.241, 16, &config, BarMetric::Mspt);
        assert_ne!(a.title_key(), different_ping.title_key());
    }

    #[test]
    fn title_key_sanitizes_negative_and_non_finite_mspt() {
        let config = Config::default();
        let neg = DisplaySnapshot::new(20.0, -5.0, 10, &config, BarMetric::Mspt);
        let nan = DisplaySnapshot::new(20.0, f64::NAN, 10, &config, BarMetric::Mspt);
        let inf = DisplaySnapshot::new(20.0, f64::INFINITY, 10, &config, BarMetric::Mspt);
        assert_eq!(neg.centi_mspt, 0);
        assert_eq!(nan.centi_mspt, 0);
        assert_eq!(inf.centi_mspt, 0);
        assert_eq!(neg.title_key(), nan.title_key());
    }

    #[test]
    fn format_centi_formats_two_decimal_places() {
        assert_eq!(format_centi(0), "0.00");
        assert_eq!(format_centi(5), "0.05");
        assert_eq!(format_centi(1924), "19.24");
        assert_eq!(format_centi(2000), "20.00");
        assert_eq!(format_centi(u64::MAX), "184467440737095516.15");
    }

    #[test]
    fn centi_value_saturates_safely_on_extreme_floats() {
        use super::centi_value;

        assert_eq!(centi_value(f64::MAX), u64::MAX);
        assert_eq!(centi_value(-0.0), 0);
        assert_eq!(centi_value(f64::NEG_INFINITY), 0);
        assert_eq!(centi_value(f64::NAN), 0);
    }
}
