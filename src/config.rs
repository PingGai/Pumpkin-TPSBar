//! TOML configuration loading, validation, and default template creation.

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    i18n::{Language, diagnostic, parse_locale},
    storage::{io_error, read_bounded_string},
};

pub const DEFAULT_CONFIG_TEMPLATE: &str = include_str!("../assets/config.default.toml");
const CONFIG_FILE_NAME: &str = "config.toml";
const CONFIG_SCHEMA_VERSION: u32 = 1;
const DEFAULT_FALLBACK_LANGUAGE: Language = Language::En;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BarMetric {
    #[default]
    Mspt,
    Tps,
    Ping,
}

impl BarMetric {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Mspt => "MSPT",
            Self::Tps => "TPS",
            Self::Ping => "Ping",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BarConfig {
    pub metric: BarMetric,
    pub mspt_full: f64,
    pub ping_full: f64,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            metric: BarMetric::Mspt,
            mspt_full: 50.0,
            ping_full: 200.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub refresh_interval_ticks: u64,
    pub target_tps: f64,
    pub bar: BarConfig,
    pub fallback_locale: String,
    pub permission: PermissionConfig,
    pub thresholds: ThresholdConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            refresh_interval_ticks: 20,
            target_tps: 20.0,
            bar: BarConfig::default(),
            fallback_locale: DEFAULT_FALLBACK_LANGUAGE.bcp47().to_string(),
            permission: PermissionConfig::default(),
            thresholds: ThresholdConfig::default(),
        }
    }
}

impl Config {
    pub fn fallback_language(&self) -> Language {
        parse_locale(&self.fallback_locale).unwrap_or(DEFAULT_FALLBACK_LANGUAGE)
    }

    fn validate(&self) -> Result<(), String> {
        let error_language = self.fallback_language();
        let error = |key| diagnostic(error_language, key, &[]);
        if self.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(diagnostic(
                error_language,
                "config.schema",
                &[
                    ("actual", &self.schema_version.to_string()),
                    ("expected", &CONFIG_SCHEMA_VERSION.to_string()),
                ],
            ));
        }
        if parse_locale(&self.fallback_locale).is_none() {
            return Err(diagnostic(
                error_language,
                "config.locale",
                &[
                    ("value", &self.fallback_locale),
                    ("supported", Language::supported_codes_list()),
                ],
            ));
        }
        if !(5..=1_200).contains(&self.refresh_interval_ticks) {
            return Err(error("config.refresh"));
        }
        if !self.target_tps.is_finite() || !(1.0..=100.0).contains(&self.target_tps) {
            return Err(error("config.tps"));
        }
        for (name, value) in [
            ("bar.mspt_full", self.bar.mspt_full),
            ("bar.ping_full", self.bar.ping_full),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(diagnostic(
                    error_language,
                    "config.positive",
                    &[("name", name)],
                ));
            }
        }
        if self.permission.default_op_level > 4 {
            return Err(error("config.permission"));
        }
        let mspt = self.thresholds.mspt;
        let tps = self.thresholds.tps;
        let ping = self.thresholds.ping;
        for (name, values) in [
            ("thresholds.mspt", [mspt.green, mspt.yellow, mspt.gold]),
            ("thresholds.tps", [tps.red, tps.gold, tps.yellow]),
            (
                "thresholds.ping",
                [
                    f64::from(ping.green),
                    f64::from(ping.yellow),
                    f64::from(ping.gold),
                ],
            ),
        ] {
            if values
                .iter()
                .any(|value| !value.is_finite() || *value < 0.0)
                || !(values[0] < values[1] && values[1] < values[2])
            {
                return Err(diagnostic(
                    error_language,
                    "config.thresholds",
                    &[("name", name)],
                ));
            }
        }
        if tps.yellow > self.target_tps {
            return Err(diagnostic(
                error_language,
                "config.tps_thresholds",
                &[("target", &self.target_tps.to_string())],
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionConfig {
    pub default_op_level: u8,
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            default_op_level: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ThresholdConfig {
    pub mspt: MsptThresholds,
    pub tps: TpsThresholds,
    pub ping: PingThresholds,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MsptThresholds {
    #[serde(rename = "green_below")]
    pub green: f64,
    #[serde(rename = "yellow_below")]
    pub yellow: f64,
    #[serde(rename = "gold_below")]
    pub gold: f64,
}

impl Default for MsptThresholds {
    fn default() -> Self {
        Self {
            green: 35.0,
            yellow: 50.0,
            gold: 80.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TpsThresholds {
    #[serde(rename = "red_below")]
    pub red: f64,
    #[serde(rename = "gold_below")]
    pub gold: f64,
    #[serde(rename = "yellow_below")]
    pub yellow: f64,
}

impl Default for TpsThresholds {
    fn default() -> Self {
        Self {
            red: 12.0,
            gold: 17.0,
            yellow: 19.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PingThresholds {
    #[serde(rename = "green_at_most")]
    pub green: u32,
    #[serde(rename = "yellow_at_most")]
    pub yellow: u32,
    #[serde(rename = "gold_at_most")]
    pub gold: u32,
}

impl Default for PingThresholds {
    fn default() -> Self {
        Self {
            green: 60,
            yellow: 120,
            gold: 200,
        }
    }
}

pub struct ConfigLoadResult {
    pub config: Config,
    pub warning: Option<String>,
    pub path: PathBuf,
}

pub fn load_or_create(data_folder: &Path) -> Result<ConfigLoadResult, String> {
    let default_lang = DEFAULT_FALLBACK_LANGUAGE;
    fs::create_dir_all(data_folder).map_err(|error| io_error(data_folder, &error, default_lang))?;
    let path = data_folder.join(CONFIG_FILE_NAME);
    create_default_file_if_missing(&path, default_lang)?;
    let raw = read_bounded_string(&path, default_lang)?.ok_or_else(|| {
        io_error(
            &path,
            &std::io::Error::from(ErrorKind::NotFound),
            default_lang,
        )
    })?;
    match toml::from_str::<Config>(&raw) {
        Ok(config) => match config.validate() {
            Ok(()) => Ok(ConfigLoadResult {
                config,
                warning: None,
                path,
            }),
            Err(error) => {
                let mut fallback_config = Config::default();
                if parse_locale(&config.fallback_locale).is_some() {
                    fallback_config.fallback_locale = config.fallback_locale;
                }
                let warn_lang = fallback_config.fallback_language();
                Ok(ConfigLoadResult {
                    warning: Some(diagnostic(
                        warn_lang,
                        "config.fallback",
                        &[("path", &path.display().to_string()), ("error", &error)],
                    )),
                    config: fallback_config,
                    path,
                })
            }
        },
        Err(error) => Ok(ConfigLoadResult {
            config: Config::default(),
            warning: Some(diagnostic(
                default_lang,
                "config.fallback",
                &[
                    ("path", &path.display().to_string()),
                    ("error", &error.to_string()),
                ],
            )),
            path,
        }),
    }
}

fn create_default_file_if_missing(path: &Path, language: Language) -> Result<(), String> {
    let file = OpenOptions::new().write(true).create_new(true).open(path);
    let mut file = match file {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(()),
        Err(error) => return Err(io_error(path, &error, language)),
    };
    let write_result = file
        .write_all(DEFAULT_CONFIG_TEMPLATE.as_bytes())
        .and_then(|()| file.sync_all());
    if let Err(error) = write_result {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(io_error(path, &error, language));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Config, DEFAULT_CONFIG_TEMPLATE, load_or_create};
    use crate::{
        i18n::Language,
        storage::{MAX_FILE_BYTES, temporary_directory},
    };

    #[test]
    fn bundled_template_matches_defaults() {
        let parsed = toml::from_str::<Config>(DEFAULT_CONFIG_TEMPLATE);
        assert_eq!(parsed, Ok(Config::default()));
    }

    #[test]
    fn invalid_threshold_order_is_rejected() {
        let mut config = Config::default();
        config.thresholds.mspt.yellow = config.thresholds.mspt.green;
        assert!(config.validate().is_err());
    }

    #[test]
    fn tps_yellow_threshold_exceeding_target_tps_is_rejected() {
        let mut config = Config {
            target_tps: 10.0,
            ..Config::default()
        };
        assert!(config.validate().is_err());

        config.thresholds.tps.red = 5.0;
        config.thresholds.tps.gold = 8.0;
        config.thresholds.tps.yellow = 10.0;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn legacy_fallback_locales_remain_compatible() -> Result<(), String> {
        for (raw_locale, expected) in [("zh_cn", Language::ZhHans), ("en_us", Language::En)] {
            let directory = temporary_directory("legacy-locale");
            fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            fs::write(
                directory.join("config.toml"),
                format!("schema_version = 1\nfallback_locale = \"{raw_locale}\"\n"),
            )
            .map_err(|error| error.to_string())?;
            let loaded = load_or_create(&directory)?;
            assert!(loaded.warning.is_none());
            assert_eq!(loaded.config.fallback_language(), expected);
            let _ = fs::remove_dir_all(directory);
        }
        Ok(())
    }

    #[test]
    fn unsupported_fallback_locale_is_rejected_and_resets_to_default() -> Result<(), String> {
        let directory = temporary_directory("bad-locale");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        fs::write(
            directory.join("config.toml"),
            "schema_version = 1\nfallback_locale = \"xx_yy\"\n",
        )
        .map_err(|error| error.to_string())?;
        let loaded = load_or_create(&directory)?;
        let warning = loaded.warning.ok_or("expected validation warning")?;
        assert!(warning.contains("xx_yy"));
        assert_eq!(loaded.config.fallback_locale, "en");
        assert_eq!(loaded.config.fallback_language(), Language::En);
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn validation_warning_uses_and_retains_parsed_fallback_locale() -> Result<(), String> {
        let directory = temporary_directory("locale");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        fs::write(
            directory.join("config.toml"),
            "schema_version = 1\nrefresh_interval_ticks = 1\nfallback_locale = \"zh_cn\"\n",
        )
        .map_err(|error| error.to_string())?;
        let loaded = load_or_create(&directory)?;
        let warning = loaded.warning.ok_or("expected validation warning")?;
        assert!(warning.contains("refresh_interval_ticks"));
        assert_eq!(loaded.config.fallback_language(), Language::ZhHans);
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn parse_error_warning_uses_default_locale() -> Result<(), String> {
        let directory = temporary_directory("parse");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        fs::write(directory.join("config.toml"), "not valid = [toml")
            .map_err(|error| error.to_string())?;
        let loaded = load_or_create(&directory)?;
        let warning = loaded.warning.ok_or("expected parse warning")?;
        assert!(warning.contains("config.toml"));
        assert_eq!(loaded.config.fallback_language(), Language::En);
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn oversized_config_file_is_rejected() -> Result<(), String> {
        let directory = temporary_directory("oversized");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        fs::write(
            directory.join("config.toml"),
            vec![b'#'; MAX_FILE_BYTES + 1],
        )
        .map_err(|error| error.to_string())?;
        let Err(error) = load_or_create(&directory) else {
            return Err("expected oversized config error".to_string());
        };
        assert!(error.contains(&MAX_FILE_BYTES.to_string()));
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn unknown_config_fields_trigger_fallback_warning() -> Result<(), String> {
        let cases = [
            ("top-level", "schema_version = 1\nrefresh_interval = 10\n"),
            (
                "section",
                "schema_version = 1\n[permissions]\ndefault_op_level = 2\n",
            ),
            ("bar", "schema_version = 1\n[bar]\nextra = 1\n"),
            (
                "permission",
                "schema_version = 1\n[permission]\nlevel = 2\n",
            ),
            (
                "thresholds",
                "schema_version = 1\n[thresholds]\nextra = 1\n",
            ),
            (
                "mspt",
                "schema_version = 1\n[thresholds.mspt]\ngreen = 30.0\n",
            ),
            ("tps", "schema_version = 1\n[thresholds.tps]\nred = 10.0\n"),
            (
                "ping",
                "schema_version = 1\n[thresholds.ping]\ngreen = 50\n",
            ),
        ];
        for (tag, raw) in cases {
            let directory = temporary_directory(&format!("unknown-{tag}"));
            fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            fs::write(directory.join("config.toml"), raw).map_err(|error| error.to_string())?;
            let loaded = load_or_create(&directory)?;
            let warning = loaded
                .warning
                .ok_or_else(|| format!("expected unknown-field warning for {tag}"))?;
            assert!(warning.contains("unknown field"), "{tag}: {warning}");
            assert_eq!(loaded.config, Config::default());
            let _ = fs::remove_dir_all(directory);
        }
        Ok(())
    }

    #[test]
    fn validation_boundaries_enforce_all_limits() {
        for bad_schema in [0, 2] {
            let config = Config {
                schema_version: bad_schema,
                ..Config::default()
            };
            assert!(config.validate().is_err());
        }
        for (ticks, expected_ok) in [(4, false), (5, true), (1_200, true), (1_201, false)] {
            let config = Config {
                refresh_interval_ticks: ticks,
                ..Config::default()
            };
            assert_eq!(config.validate().is_ok(), expected_ok, "ticks={ticks}");
        }
        for bad_tps in [0.99, 100.01, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let config = Config {
                target_tps: bad_tps,
                ..Config::default()
            };
            assert!(config.validate().is_err(), "target_tps={bad_tps}");
        }
        let mut min_tps = Config {
            target_tps: 1.0,
            ..Config::default()
        };
        min_tps.thresholds.tps.red = 0.2;
        min_tps.thresholds.tps.gold = 0.5;
        min_tps.thresholds.tps.yellow = 1.0;
        assert!(min_tps.validate().is_ok());
        assert!(
            Config {
                target_tps: 100.0,
                ..Config::default()
            }
            .validate()
            .is_ok()
        );
        for bad_full in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut mspt_cfg = Config::default();
            mspt_cfg.bar.mspt_full = bad_full;
            assert!(mspt_cfg.validate().is_err());

            let mut ping_cfg = Config::default();
            ping_cfg.bar.ping_full = bad_full;
            assert!(ping_cfg.validate().is_err());
        }
        for (level, expected_ok) in [(0, true), (4, true), (5, false)] {
            let mut config = Config::default();
            config.permission.default_op_level = level;
            assert_eq!(config.validate().is_ok(), expected_ok, "op={level}");
        }
    }

    #[test]
    fn partial_toml_override_inherits_defaults_and_accepts_all_locales() -> Result<(), String> {
        let parsed: Config =
            toml::from_str("refresh_interval_ticks = 40\n[bar]\nmetric = \"tps\"\n")
                .map_err(|error| error.to_string())?;
        assert!(parsed.validate().is_ok());
        assert_eq!(parsed.refresh_interval_ticks, 40);
        assert_eq!(parsed.bar.metric, super::BarMetric::Tps);
        assert!((parsed.target_tps - Config::default().target_tps).abs() < f64::EPSILON);
        assert_eq!(parsed.permission, Config::default().permission);
        assert_eq!(parsed.thresholds, Config::default().thresholds);

        for language in Language::ALL {
            let config = Config {
                fallback_locale: language.bcp47().to_string(),
                ..Config::default()
            };
            assert!(config.validate().is_ok(), "{}", language.bcp47());
            assert_eq!(config.fallback_language(), language);
        }
        for (alias, expected) in [
            ("zh_cn", Language::ZhHans),
            ("zh_tw", Language::ZhHant),
            ("en_us", Language::En),
            ("pt_br", Language::Pt),
        ] {
            let config = Config {
                fallback_locale: alias.to_string(),
                ..Config::default()
            };
            assert!(config.validate().is_ok(), "{alias}");
            assert_eq!(config.fallback_language(), expected);
        }
        Ok(())
    }
}
