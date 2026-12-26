use pumpkin_plugin_api::{
    boss_bar::BossBarColor,
    text::{NamedColor, TextComponent},
};

use crate::{
    config::{BarMetric, Config},
    i18n::{LanguageFamily, Localizer, resolve_language_family},
    metrics::{
        Severity, bar_progress, displayed_mspt, displayed_tps, mspt_severity, ping_severity,
        tps_severity,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleRenderKey {
    locale: LanguageFamily,
    centi_tps: u64,
    tps_severity: Severity,
    centi_mspt: u64,
    mspt_severity: Severity,
    ping: u32,
    ping_severity: Severity,
}

pub struct DisplaySnapshot {
    pub progress: f32,
    pub bar_severity: Severity,
    centi_tps: u64,
    centi_mspt: u64,
    ping: u32,
    tps_severity: Severity,
    mspt_severity: Severity,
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
            mspt_severity: bar_severity,
            ping_severity: ping_severity(ping, config.thresholds.ping),
        }
    }

    pub const fn bossbar_color(&self) -> BossBarColor {
        match self.bar_severity {
            Severity::Green => BossBarColor::Green,
            Severity::Yellow | Severity::Gold => BossBarColor::Yellow,
            Severity::Red => BossBarColor::Red,
        }
    }

    pub fn title_key(&self, locale: &str, fallback: &str) -> TitleRenderKey {
        TitleRenderKey {
            locale: resolve_language_family(locale, fallback),
            centi_tps: self.centi_tps,
            tps_severity: self.tps_severity,
            centi_mspt: self.centi_mspt,
            mspt_severity: self.mspt_severity,
            ping: self.ping,
            ping_severity: self.ping_severity,
        }
    }

    pub fn title(&self, localizer: Localizer, locale: &str, fallback: &str) -> TextComponent {
        let label = |key| localizer.text(locale, fallback, key);
        let ms_unit = label("player.bar.ms");
        gray_text(label("player.bar.tps"))
            .add_child(colored_text(
                &format_centi(self.centi_tps),
                self.tps_severity,
            ))
            .add_child(gray_text(label("player.bar.mspt")))
            .add_child(colored_text(
                &format_centi(self.centi_mspt),
                self.mspt_severity,
            ))
            .add_child(gray_text(ms_unit))
            .add_child(gray_text(label("player.bar.ping")))
            .add_child(colored_text(&self.ping.to_string(), self.ping_severity))
            .add_child(gray_text(ms_unit))
    }
}

fn centi_value(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let scaled = (value * 100.0).round_ties_even();
    // 仅用于非负有限指标的 0.01 精度显示与去重键，超出 u64 上限时饱和。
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
    use super::{DisplaySnapshot, format_centi};
    use crate::config::{BarMetric, Config};

    #[test]
    fn title_key_matches_equivalent_samples_and_detects_changes() {
        let config = Config::default();
        let a = DisplaySnapshot::new(20.0, 19.241, 15, &config, BarMetric::Mspt);
        let b = DisplaySnapshot::new(25.0, 19.244, 15, &config, BarMetric::Mspt);
        assert_eq!(a.title_key("zh_cn", "en_us"), b.title_key("zh-CN", "en_us"));

        let different_ping = DisplaySnapshot::new(20.0, 19.241, 16, &config, BarMetric::Mspt);
        assert_ne!(
            a.title_key("zh_cn", "en_us"),
            different_ping.title_key("zh_cn", "en_us")
        );

        let different_locale = a.title_key("en_us", "zh_cn");
        assert_ne!(a.title_key("zh_cn", "en_us"), different_locale);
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
        assert_eq!(
            neg.title_key("en_us", "en_us"),
            nan.title_key("en_us", "en_us")
        );
    }

    #[test]
    fn format_centi_formats_two_decimal_places() {
        assert_eq!(format_centi(0), "0.00");
        assert_eq!(format_centi(5), "0.05");
        assert_eq!(format_centi(1924), "19.24");
        assert_eq!(format_centi(2000), "20.00");
    }
}
