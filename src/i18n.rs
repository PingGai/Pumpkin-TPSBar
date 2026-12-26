use std::{collections::BTreeMap, sync::LazyLock};

use serde::Deserialize;

const EN_US: &str = include_str!("../assets/lang/en_us.json");
const ZH_CN: &str = include_str!("../assets/lang/zh_cn.json");
static CATALOGS: LazyLock<Result<Catalogs, String>> = LazyLock::new(Catalogs::parse);

#[derive(Deserialize)]
struct Catalog {
    player: BTreeMap<String, String>,
    diagnostic: BTreeMap<String, String>,
}

struct Catalogs {
    en_us: Catalog,
    zh_cn: Catalog,
}

impl Catalogs {
    fn parse() -> Result<Self, String> {
        // 语言目录本身无效时只能返回稳定的诊断标识；正常启动由测试保证目录完整。
        let en_us = serde_json::from_str(EN_US)
            .map_err(|error| format!("diagnostic.locale_invalid: en_us: {error}"))?;
        let zh_cn = serde_json::from_str(ZH_CN)
            .map_err(|error| format!("diagnostic.locale_invalid: zh_cn: {error}"))?;
        Ok(Self { en_us, zh_cn })
    }

    fn catalog_for(&self, player_locale: &str, fallback_locale: &str) -> &Catalog {
        match resolve_language_family(player_locale, fallback_locale) {
            LanguageFamily::Chinese => &self.zh_cn,
            LanguageFamily::English => &self.en_us,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Localizer {
    catalogs: Option<&'static Catalogs>,
}

impl Localizer {
    pub fn load() -> Result<Self, String> {
        let catalogs = CATALOGS.as_ref().map_err(Clone::clone)?;
        Ok(Self {
            catalogs: Some(catalogs),
        })
    }

    pub fn text<'a>(self, player_locale: &str, fallback_locale: &str, key: &'a str) -> &'a str {
        let Some(catalogs) = self.catalogs.or_else(|| CATALOGS.as_ref().ok()) else {
            return key;
        };
        let catalog = catalogs.catalog_for(player_locale, fallback_locale);
        lookup(catalog, key)
            .or_else(|| lookup(&catalogs.en_us, key))
            .unwrap_or(key)
    }

    pub fn message(
        self,
        player_locale: &str,
        fallback_locale: &str,
        key: &str,
        replacements: &[(&str, &str)],
    ) -> String {
        let template = self.text(player_locale, fallback_locale, key);
        if replacements.is_empty() {
            return template.to_owned();
        }
        apply_replacements(template, replacements)
    }
}

pub fn diagnostic(locale: &str, key: &str, replacements: &[(&str, &str)]) -> String {
    match CATALOGS.as_ref() {
        Ok(catalogs) => {
            let localizer = Localizer {
                catalogs: Some(catalogs),
            };
            localizer.message(locale, "en_us", &format!("diagnostic.{key}"), replacements)
        }
        Err(error) => error.clone(),
    }
}

fn lookup<'a>(catalog: &'a Catalog, key: &str) -> Option<&'a str> {
    let (namespace, key) = key.split_once('.')?;
    match namespace {
        "player" => catalog.player.get(key).map(String::as_str),
        "diagnostic" => catalog.diagnostic.get(key).map(String::as_str),
        _ => None,
    }
}

fn apply_replacements(template: &str, replacements: &[(&str, &str)]) -> String {
    // 只处理原模板里的占位符，替换内容中的花括号不会再次被解释。
    let mut message = String::with_capacity(template.len());
    let mut remaining = template;
    while let Some(start) = remaining.find('{') {
        message.push_str(&remaining[..start]);
        let after_open = &remaining[start + 1..];
        let Some(end_offset) = after_open.find('}') else {
            message.push_str(&remaining[start..]);
            return message;
        };
        let candidate = &after_open[..end_offset];
        if let Some(nested_open) = candidate.find('{') {
            // 未闭合的 '{' 之后出现新的 '{' 时，原样输出前缀并从新 '{' 继续解析。
            let next_open = start + 1 + nested_open;
            message.push_str(&remaining[start..next_open]);
            remaining = &remaining[next_open..];
            continue;
        }
        if let Some((_, value)) = replacements.iter().find(|(name, _)| *name == candidate) {
            message.push_str(value);
        } else {
            message.push_str(&remaining[start..=start + 1 + end_offset]);
        }
        remaining = &after_open[end_offset + 1..];
    }
    message.push_str(remaining);
    message
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageFamily {
    Chinese,
    English,
}

pub fn language_family(locale: &str) -> Option<LanguageFamily> {
    let bytes = locale.trim().as_bytes();
    let prefix = bytes.get(..2)?;
    let valid_tail = match bytes.get(2) {
        None => true,
        Some(b'_' | b'-') => bytes.len() > 3,
        Some(_) => false,
    };
    if !valid_tail {
        return None;
    }
    if prefix.eq_ignore_ascii_case(b"zh") {
        Some(LanguageFamily::Chinese)
    } else if prefix.eq_ignore_ascii_case(b"en") {
        Some(LanguageFamily::English)
    } else {
        None
    }
}

pub fn resolve_language_family(player_locale: &str, fallback_locale: &str) -> LanguageFamily {
    language_family(player_locale)
        .or_else(|| language_family(fallback_locale))
        .unwrap_or(LanguageFamily::English)
}

pub fn is_supported_locale(locale: &str) -> bool {
    language_family(locale).is_some()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{
        EN_US, LanguageFamily, Localizer, ZH_CN, apply_replacements, is_supported_locale,
        language_family,
    };

    #[test]
    fn locale_selection_and_fallback_work() -> Result<(), String> {
        let localizer = Localizer::load()?;
        assert_eq!(
            localizer.message("zh-CN", "en_us", "player.command.enabled", &[]),
            "TPSBar 已开启。"
        );
        assert_eq!(
            localizer.message("unknown", "en_us", "player.command.enabled", &[]),
            "TPSBar enabled."
        );
        assert_eq!(
            localizer.message("unknown", "zh_cn", "player.command.enabled", &[]),
            "TPSBar 已开启。"
        );
        assert_eq!(
            localizer.message("en_us", "zh_cn", "player.command.enabled", &[]),
            "TPSBar enabled."
        );
        Ok(())
    }

    #[test]
    fn text_fast_path_returns_catalog_slice() -> Result<(), String> {
        let localizer = Localizer::load()?;
        assert_eq!(localizer.text("en_us", "zh_cn", "player.bar.ms"), " ms");
        assert_eq!(
            localizer.text("en_us", "zh_cn", "player.missing.key"),
            "player.missing.key"
        );
        Ok(())
    }

    #[test]
    fn language_family_parses_without_accepting_invalid_prefixes() {
        assert_eq!(language_family("zh"), Some(LanguageFamily::Chinese));
        assert_eq!(language_family(" zh-CN "), Some(LanguageFamily::Chinese));
        assert_eq!(language_family("zh_hans_cn"), Some(LanguageFamily::Chinese));
        assert_eq!(language_family("EN"), Some(LanguageFamily::English));
        assert_eq!(language_family("en_us"), Some(LanguageFamily::English));
        assert_eq!(language_family("en-GB"), Some(LanguageFamily::English));
        assert!(!is_supported_locale(""));
        assert!(!is_supported_locale("zh_"));
        assert!(!is_supported_locale("en-"));
        assert!(!is_supported_locale("cn"));
        assert!(!is_supported_locale("english"));
        assert!(!is_supported_locale("fr_fr"));
    }

    #[test]
    fn catalogs_have_matching_keys_and_placeholders() -> Result<(), String> {
        let en: serde_json::Value = serde_json::from_str(EN_US).map_err(|e| e.to_string())?;
        let zh: serde_json::Value = serde_json::from_str(ZH_CN).map_err(|e| e.to_string())?;
        for namespace in ["player", "diagnostic"] {
            let en = en[namespace].as_object().ok_or("missing en namespace")?;
            let zh = zh[namespace].as_object().ok_or("missing zh namespace")?;
            assert_eq!(en.keys().collect::<Vec<_>>(), zh.keys().collect::<Vec<_>>());
            for key in en.keys() {
                let placeholders = |text: &str| -> BTreeSet<String> {
                    text.split('{')
                        .skip(1)
                        .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_string()))
                        .collect()
                };
                assert_eq!(
                    placeholders(en[key].as_str().ok_or("not text")?),
                    placeholders(zh[key].as_str().ok_or("not text")?),
                    "{namespace}.{key}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn replacement_values_are_not_interpreted_again() -> Result<(), String> {
        let localizer = Localizer::load()?;
        let message = localizer.message(
            "en_us",
            "en_us",
            "diagnostic.io",
            &[("path", "{error}"), ("error", "disk full")],
        );
        assert_eq!(message, "Unable to access {error}: disk full");
        Ok(())
    }

    #[test]
    fn unclosed_brace_does_not_skip_subsequent_placeholder() {
        assert_eq!(apply_replacements("{a {b}", &[("b", "ok")]), "{a ok");
        assert_eq!(
            apply_replacements("错误：{未闭合 {name}", &[("name", "值")]),
            "错误：{未闭合 值"
        );
        assert_eq!(apply_replacements("{{a}}", &[("a", "X")]), "{X}");
        assert_eq!(apply_replacements("{a", &[("a", "X")]), "{a");
    }
}
