//! Built-in 20-language BCP 47 localization and locale tag resolution.

use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Language {
    En = 0,
    ZhHans,
    ZhHant,
    Hi,
    Es,
    Fr,
    Ar,
    Bn,
    Pt,
    Ru,
    Id,
    De,
    Ja,
    Tr,
    Vi,
    Ko,
    It,
    Pl,
    Uk,
    Nl,
}

struct LanguageMeta {
    bcp47: &'static str,
    native_name: &'static str,
    english_name: &'static str,
    aliases: &'static [&'static str],
    raw_json: &'static str,
}

#[derive(Deserialize)]
struct Catalog {
    player: BTreeMap<String, String>,
    #[serde(default)]
    diagnostic: BTreeMap<String, String>,
}

const SUPPORTED_CODES_LIST: &str =
    "en, zh-Hans, zh-Hant, hi, es, fr, ar, bn, pt, ru, id, de, ja, tr, vi, ko, it, pl, uk, nl";

const METADATA: [LanguageMeta; Language::COUNT] = [
    LanguageMeta {
        bcp47: "en",
        native_name: "English",
        english_name: "English",
        aliases: &["en_us", "en_gb", "us", "gb"],
        raw_json: include_str!("../assets/lang/en.json"),
    },
    LanguageMeta {
        bcp47: "zh-Hans",
        native_name: "简体中文",
        english_name: "Chinese (Simplified)",
        aliases: &["zh_cn", "cn", "hans", "sg"],
        raw_json: include_str!("../assets/lang/zh-Hans.json"),
    },
    LanguageMeta {
        bcp47: "zh-Hant",
        native_name: "繁體中文",
        english_name: "Chinese (Traditional)",
        aliases: &["zh_tw", "zh_hk", "tw", "hk", "mo", "hant", "lzh", "yue"],
        raw_json: include_str!("../assets/lang/zh-Hant.json"),
    },
    LanguageMeta {
        bcp47: "hi",
        native_name: "हिन्दी",
        english_name: "Hindi",
        aliases: &["hi_in"],
        raw_json: include_str!("../assets/lang/hi.json"),
    },
    LanguageMeta {
        bcp47: "es",
        native_name: "Español",
        english_name: "Spanish",
        aliases: &["es_es", "es_mx", "mx", "esan"],
        raw_json: include_str!("../assets/lang/es.json"),
    },
    LanguageMeta {
        bcp47: "fr",
        native_name: "Français",
        english_name: "French",
        aliases: &["fr_fr", "fr_ca"],
        raw_json: include_str!("../assets/lang/fr.json"),
    },
    LanguageMeta {
        bcp47: "ar",
        native_name: "العربية",
        english_name: "Arabic",
        aliases: &["ar_sa", "ar_eg"],
        raw_json: include_str!("../assets/lang/ar.json"),
    },
    LanguageMeta {
        bcp47: "bn",
        native_name: "বাংলা",
        english_name: "Bengali",
        aliases: &["bn_bd", "bn_in"],
        raw_json: include_str!("../assets/lang/bn.json"),
    },
    LanguageMeta {
        bcp47: "pt",
        native_name: "Português",
        english_name: "Portuguese",
        aliases: &["pt_br", "pt_pt", "br"],
        raw_json: include_str!("../assets/lang/pt.json"),
    },
    LanguageMeta {
        bcp47: "ru",
        native_name: "Русский",
        english_name: "Russian",
        aliases: &["ru_ru", "rpr"],
        raw_json: include_str!("../assets/lang/ru.json"),
    },
    LanguageMeta {
        bcp47: "id",
        native_name: "Bahasa Indonesia",
        english_name: "Indonesian",
        aliases: &["id_id", "in_id"],
        raw_json: include_str!("../assets/lang/id.json"),
    },
    LanguageMeta {
        bcp47: "de",
        native_name: "Deutsch",
        english_name: "German",
        aliases: &["de_de", "de_at", "de_ch"],
        raw_json: include_str!("../assets/lang/de.json"),
    },
    LanguageMeta {
        bcp47: "ja",
        native_name: "日本語",
        english_name: "Japanese",
        aliases: &["ja_jp", "jp"],
        raw_json: include_str!("../assets/lang/ja.json"),
    },
    LanguageMeta {
        bcp47: "tr",
        native_name: "Türkçe",
        english_name: "Turkish",
        aliases: &["tr_tr"],
        raw_json: include_str!("../assets/lang/tr.json"),
    },
    LanguageMeta {
        bcp47: "vi",
        native_name: "Tiếng Việt",
        english_name: "Vietnamese",
        aliases: &["vi_vn", "vn"],
        raw_json: include_str!("../assets/lang/vi.json"),
    },
    LanguageMeta {
        bcp47: "ko",
        native_name: "한국어",
        english_name: "Korean",
        aliases: &["ko_kr", "kr"],
        raw_json: include_str!("../assets/lang/ko.json"),
    },
    LanguageMeta {
        bcp47: "it",
        native_name: "Italiano",
        english_name: "Italian",
        aliases: &["it_it"],
        raw_json: include_str!("../assets/lang/it.json"),
    },
    LanguageMeta {
        bcp47: "pl",
        native_name: "Polski",
        english_name: "Polish",
        aliases: &["pl_pl"],
        raw_json: include_str!("../assets/lang/pl.json"),
    },
    LanguageMeta {
        bcp47: "uk",
        native_name: "Українська",
        english_name: "Ukrainian",
        aliases: &["uk_ua", "ua"],
        raw_json: include_str!("../assets/lang/uk.json"),
    },
    LanguageMeta {
        bcp47: "nl",
        native_name: "Nederlands",
        english_name: "Dutch",
        aliases: &["nl_nl", "nl_be"],
        raw_json: include_str!("../assets/lang/nl.json"),
    },
];

static CATALOGS: [OnceLock<Result<Catalog, String>>; Language::COUNT] =
    [const { OnceLock::new() }; Language::COUNT];

impl Language {
    pub const COUNT: usize = 20;

    pub const ALL: [Self; Self::COUNT] = [
        Self::En,
        Self::ZhHans,
        Self::ZhHant,
        Self::Hi,
        Self::Es,
        Self::Fr,
        Self::Ar,
        Self::Bn,
        Self::Pt,
        Self::Ru,
        Self::Id,
        Self::De,
        Self::Ja,
        Self::Tr,
        Self::Vi,
        Self::Ko,
        Self::It,
        Self::Pl,
        Self::Uk,
        Self::Nl,
    ];

    const fn meta(self) -> &'static LanguageMeta {
        &METADATA[self as usize]
    }

    pub const fn bcp47(self) -> &'static str {
        self.meta().bcp47
    }

    pub const fn native_name(self) -> &'static str {
        self.meta().native_name
    }

    pub const fn english_name(self) -> &'static str {
        self.meta().english_name
    }

    pub fn display_label(self) -> String {
        format!("{} ({})", self.native_name(), self.bcp47())
    }

    pub const fn supported_codes_list() -> &'static str {
        SUPPORTED_CODES_LIST
    }

    pub fn matches_suggestion_filter(self, query: &str) -> bool {
        let query = query.trim();
        if query.is_empty() || parse_locale(query) == Some(self) {
            return true;
        }
        if starts_with_ascii_ci(self.bcp47(), query)
            || self
                .meta()
                .aliases
                .iter()
                .any(|alias| starts_with_ascii_ci(alias, query))
        {
            return true;
        }
        let query_lower = query.to_lowercase();
        if word_prefix_matches(self.english_name(), &query_lower)
            || word_prefix_matches(self.native_name(), &query_lower)
        {
            return true;
        }
        !query.is_ascii() && self.native_name().to_lowercase().contains(&query_lower)
    }
}

pub fn ensure_loaded(language: Language) -> Result<(), String> {
    catalog_entry(language)
        .as_ref()
        .map(|_| ())
        .map_err(Clone::clone)
}

pub fn player(language: Language, key: &str) -> &str {
    catalog(language)
        .and_then(|cat| cat.player.get(key))
        .or_else(|| catalog(Language::En).and_then(|cat| cat.player.get(key)))
        .map_or(key, String::as_str)
}

pub fn player_fmt(language: Language, key: &str, replacements: &[(&str, &str)]) -> String {
    let template = player(language, key);
    if replacements.is_empty() {
        return template.to_owned();
    }
    apply_replacements(template, replacements)
}

pub fn diagnostic(language: Language, key: &str, replacements: &[(&str, &str)]) -> String {
    let template = catalog(language)
        .and_then(|cat| cat.diagnostic.get(key))
        .or_else(|| catalog(Language::En).and_then(|cat| cat.diagnostic.get(key)))
        .map_or(key, String::as_str);
    if replacements.is_empty() {
        return template.to_owned();
    }
    apply_replacements(template, replacements)
}

pub fn resolve_language(
    override_language: Option<Language>,
    client_locale: &str,
    fallback: Language,
) -> Language {
    override_language
        .or_else(|| parse_locale(client_locale))
        .unwrap_or(fallback)
}

/// Zero-allocation locale parser accepting standard BCP 47, Minecraft Java,
/// Minecraft Bedrock, and legacy `TPSBar` locale tags.
pub fn parse_locale(input: &str) -> Option<Language> {
    const PRIMARY_MAP: &[(&str, Language)] = &[
        ("en", Language::En),
        ("enp", Language::En),
        ("enws", Language::En),
        ("lzh", Language::ZhHant),
        ("hi", Language::Hi),
        ("es", Language::Es),
        ("esan", Language::Es),
        ("fr", Language::Fr),
        ("ar", Language::Ar),
        ("bn", Language::Bn),
        ("pt", Language::Pt),
        ("ru", Language::Ru),
        ("rpr", Language::Ru),
        ("id", Language::Id),
        ("de", Language::De),
        ("bar", Language::De),
        ("ksh", Language::De),
        ("sxu", Language::De),
        ("ja", Language::Ja),
        ("tr", Language::Tr),
        ("vi", Language::Vi),
        ("ko", Language::Ko),
        ("it", Language::It),
        ("lmo", Language::It),
        ("pl", Language::Pl),
        ("szl", Language::Pl),
        ("uk", Language::Uk),
        ("nl", Language::Nl),
        ("brb", Language::Nl),
    ];
    const PAIR_MAP: &[(&str, &str, Language)] = &[
        ("lol", "us", Language::En),
        ("in", "id", Language::Id),
        ("fra", "de", Language::De),
        ("nds", "de", Language::De),
        ("vec", "it", Language::It),
        ("fur", "it", Language::It),
        ("ry", "ua", Language::Uk),
        ("li", "li", Language::Nl),
        ("fy", "nl", Language::Nl),
    ];

    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Validate all subtags upfront so malformed tails like "zh_" or "en--us" never match.
    for subtag in trimmed.split(['-', '_']) {
        if subtag.is_empty()
            || subtag.len() > 8
            || !subtag.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return None;
        }
    }

    let mut subtags = trimmed.split(['-', '_']);
    let primary = subtags.next()?;
    if primary.eq_ignore_ascii_case("zh") {
        return Some(parse_zh_subtags(subtags));
    }
    if primary.eq_ignore_ascii_case("yue") {
        let simplified = subtags.any(|subtag| subtag.eq_ignore_ascii_case("hans"));
        return Some(if simplified {
            Language::ZhHans
        } else {
            Language::ZhHant
        });
    }
    if let Some((_, language)) = PRIMARY_MAP
        .iter()
        .find(|(code, _)| primary.eq_ignore_ascii_case(code))
    {
        return Some(*language);
    }
    let second = subtags.next()?;
    PAIR_MAP
        .iter()
        .find(|(first, region, _)| {
            primary.eq_ignore_ascii_case(first) && second.eq_ignore_ascii_case(region)
        })
        .map(|(_, _, language)| *language)
}

fn parse_zh_subtags<'a>(subtags: impl Iterator<Item = &'a str>) -> Language {
    let mut script: Option<Language> = None;
    let mut trad_region = false;
    for subtag in subtags {
        if script.is_none() {
            if subtag.eq_ignore_ascii_case("hant") {
                script = Some(Language::ZhHant);
            } else if subtag.eq_ignore_ascii_case("hans") {
                script = Some(Language::ZhHans);
            }
        }
        if subtag.eq_ignore_ascii_case("tw")
            || subtag.eq_ignore_ascii_case("hk")
            || subtag.eq_ignore_ascii_case("mo")
        {
            trad_region = true;
        }
    }
    script.unwrap_or(if trad_region {
        Language::ZhHant
    } else {
        Language::ZhHans
    })
}

fn catalog_entry(language: Language) -> &'static Result<Catalog, String> {
    CATALOGS[language as usize].get_or_init(|| {
        serde_json::from_str(language.meta().raw_json).map_err(|error| {
            format!(
                "invalid bundled locale catalog {}: {error}",
                language.bcp47()
            )
        })
    })
}

fn catalog(language: Language) -> Option<&'static Catalog> {
    catalog_entry(language).as_ref().ok()
}

fn starts_with_ascii_ci(haystack: &str, prefix: &str) -> bool {
    haystack
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn word_prefix_matches(text: &str, query_lower: &str) -> bool {
    let text_lower = text.to_lowercase();
    text_lower.starts_with(query_lower)
        || text_lower
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .any(|word| word.starts_with(query_lower))
}

fn apply_replacements(template: &str, replacements: &[(&str, &str)]) -> String {
    // Only placeholders present in the original template are substituted;
    // braces inside replacement values are never re-interpreted.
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
            // Preserve an unclosed '{' literally and restart parsing at the next '{'.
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

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::{
        Language, apply_replacements, diagnostic, ensure_loaded, parse_locale, player, player_fmt,
        resolve_language,
    };

    const EXPECTED_PLAYER_KEYS: usize = 40;
    const EXPECTED_DIAGNOSTIC_KEYS: usize = 30;

    fn extract_placeholders(text: &str) -> BTreeSet<String> {
        let mut placeholders = BTreeSet::new();
        let mut remaining = text;
        while let Some(start) = remaining.find('{') {
            let after_open = &remaining[start + 1..];
            let Some(end_offset) = after_open.find('}') else {
                break;
            };
            let candidate = &after_open[..end_offset];
            if let Some(nested_open) = candidate.find('{') {
                remaining = &remaining[start + 1 + nested_open..];
                continue;
            }
            placeholders.insert(candidate.to_string());
            remaining = &after_open[end_offset + 1..];
        }
        placeholders
    }

    #[test]
    fn all_20_catalogs_parse_and_match_player_schema() -> Result<(), String> {
        let en_value: serde_json::Value =
            serde_json::from_str(Language::En.meta().raw_json).map_err(|e| e.to_string())?;
        let en_player = en_value["player"]
            .as_object()
            .ok_or("en.json missing player table")?;
        assert_eq!(en_player.len(), EXPECTED_PLAYER_KEYS);

        let expected_keys: BTreeSet<&str> = en_player.keys().map(String::as_str).collect();
        for language in Language::ALL {
            ensure_loaded(language)?;
            let value: serde_json::Value = serde_json::from_str(language.meta().raw_json)
                .map_err(|e| format!("{}: {e}", language.bcp47()))?;
            let player_map = value["player"]
                .as_object()
                .ok_or_else(|| format!("{} missing player table", language.bcp47()))?;
            let keys: BTreeSet<&str> = player_map.keys().map(String::as_str).collect();
            assert_eq!(
                keys,
                expected_keys,
                "player key mismatch for {}",
                language.bcp47()
            );
            for (key, en_entry) in en_player {
                let en_text = en_entry
                    .as_str()
                    .ok_or_else(|| format!("en.json player.{key} is not a string"))?;
                let text = player_map[key]
                    .as_str()
                    .ok_or_else(|| format!("{} player.{key} is not a string", language.bcp47()))?;
                assert!(
                    !text.trim().is_empty(),
                    "{} player.{key} must not be empty",
                    language.bcp47()
                );
                assert!(
                    !text.contains('§'),
                    "{} player.{key} must not contain raw section signs",
                    language.bcp47()
                );
                assert_eq!(
                    extract_placeholders(text),
                    extract_placeholders(en_text),
                    "{} player.{key} placeholder mismatch",
                    language.bcp47()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn diagnostic_catalogs_match_english_schema() -> Result<(), String> {
        let en_value: serde_json::Value =
            serde_json::from_str(Language::En.meta().raw_json).map_err(|e| e.to_string())?;
        let en_diag = en_value["diagnostic"]
            .as_object()
            .ok_or("en.json missing diagnostic table")?;
        assert_eq!(en_diag.len(), EXPECTED_DIAGNOSTIC_KEYS);

        let expected_keys: BTreeSet<&str> = en_diag.keys().map(String::as_str).collect();
        for required in [Language::En, Language::ZhHans, Language::ZhHant] {
            let value: serde_json::Value =
                serde_json::from_str(required.meta().raw_json).map_err(|e| e.to_string())?;
            assert!(
                value
                    .get("diagnostic")
                    .and_then(serde_json::Value::as_object)
                    .is_some(),
                "{} must include diagnostic table",
                required.bcp47()
            );
        }

        for language in Language::ALL {
            let value: serde_json::Value =
                serde_json::from_str(language.meta().raw_json).map_err(|e| e.to_string())?;
            let Some(diag_map) = value
                .get("diagnostic")
                .and_then(serde_json::Value::as_object)
            else {
                continue;
            };
            let keys: BTreeSet<&str> = diag_map.keys().map(String::as_str).collect();
            assert_eq!(
                keys,
                expected_keys,
                "diagnostic key mismatch for {}",
                language.bcp47()
            );
            for (key, en_entry) in en_diag {
                let en_text = en_entry
                    .as_str()
                    .ok_or_else(|| format!("en.json diagnostic.{key} is not a string"))?;
                let text = diag_map[key].as_str().ok_or_else(|| {
                    format!("{} diagnostic.{key} is not a string", language.bcp47())
                })?;
                assert!(
                    !text.trim().is_empty(),
                    "{} diagnostic.{key} must not be empty",
                    language.bcp47()
                );
                assert!(
                    !text.contains('§'),
                    "{} diagnostic.{key} must not contain raw section signs",
                    language.bcp47()
                );
                assert_eq!(
                    extract_placeholders(text),
                    extract_placeholders(en_text),
                    "{} diagnostic.{key} placeholder mismatch",
                    language.bcp47()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn no_orphan_language_files_exist_in_assets_lang() -> Result<(), String> {
        let lang_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("lang");
        let expected: BTreeSet<String> = Language::ALL
            .iter()
            .map(|language| format!("{}.json", language.bcp47()))
            .collect();
        let mut actual = BTreeSet::new();
        for entry in fs::read_dir(&lang_dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "non-utf8 filename in assets/lang".to_string())?;
            actual.insert(name);
        }
        assert_eq!(actual, expected);
        Ok(())
    }

    #[test]
    fn supported_codes_list_matches_all_languages() {
        let joined = Language::ALL
            .iter()
            .map(|language| language.bcp47())
            .collect::<Vec<_>>()
            .join(", ");
        assert_eq!(Language::supported_codes_list(), joined);
    }

    #[test]
    fn parse_locale_handles_bcp47_minecraft_legacy_and_rejections() {
        for language in Language::ALL {
            assert_eq!(parse_locale(language.bcp47()), Some(language));
            assert_eq!(
                parse_locale(&language.bcp47().to_ascii_uppercase()),
                Some(language)
            );
            assert_eq!(
                parse_locale(&format!("  {}  ", language.bcp47())),
                Some(language)
            );
        }

        let cases = [
            ("en_us", Language::En),
            ("en_gb", Language::En),
            ("en_pt", Language::En),
            ("en_ud", Language::En),
            ("enp", Language::En),
            ("enws", Language::En),
            ("lol_us", Language::En),
            ("zh", Language::ZhHans),
            ("zh_cn", Language::ZhHans),
            ("zh-CN", Language::ZhHans),
            ("zh_sg", Language::ZhHans),
            ("zh_my", Language::ZhHans),
            ("zh_hans_cn", Language::ZhHans),
            ("zh-Hans-TW", Language::ZhHans),
            ("yue-Hans", Language::ZhHans),
            ("zh_tw", Language::ZhHant),
            ("zh-TW", Language::ZhHant),
            ("zh_hk", Language::ZhHant),
            ("zh_mo", Language::ZhHant),
            ("zh_hant_tw", Language::ZhHant),
            ("zh-Hant-CN", Language::ZhHant),
            ("lzh", Language::ZhHant),
            ("yue", Language::ZhHant),
            ("yue_hk", Language::ZhHant),
            ("yue-Hant", Language::ZhHant),
            ("hi_in", Language::Hi),
            ("hi-Deva", Language::Hi),
            ("es_419", Language::Es),
            ("esan", Language::Es),
            ("fr_ca", Language::Fr),
            ("ar_001", Language::Ar),
            ("bn_bd", Language::Bn),
            ("pt_br", Language::Pt),
            ("pt_pt", Language::Pt),
            ("ru_ru", Language::Ru),
            ("rpr", Language::Ru),
            ("id_id", Language::Id),
            ("in_id", Language::Id),
            ("in-ID", Language::Id),
            ("de_ch", Language::De),
            ("bar", Language::De),
            ("ksh", Language::De),
            ("sxu", Language::De),
            ("fra_de", Language::De),
            ("nds_de", Language::De),
            ("ja_jp", Language::Ja),
            ("tr_cy", Language::Tr),
            ("vi_vn", Language::Vi),
            ("ko_kr", Language::Ko),
            ("it_ch", Language::It),
            ("lmo", Language::It),
            ("vec_it", Language::It),
            ("fur_it", Language::It),
            ("pl_pl", Language::Pl),
            ("szl", Language::Pl),
            ("uk_ua", Language::Uk),
            ("ry_ua", Language::Uk),
            ("nl_be", Language::Nl),
            ("brb", Language::Nl),
            ("li_li", Language::Nl),
            ("fy_nl", Language::Nl),
        ];
        for (tag, expected) in cases {
            assert_eq!(parse_locale(tag), Some(expected), "failed for {tag}");
        }

        for invalid in [
            "",
            "   ",
            "zh_",
            "en-",
            "zh--cn",
            "cn",
            "english",
            "in",
            "fra",
            "lol",
            "ry",
            "xx_yy",
            "en-123456789",
            "en_us!",
        ] {
            assert_eq!(parse_locale(invalid), None, "should reject {invalid:?}");
        }
    }

    #[test]
    fn resolve_language_precedence_and_fallbacks_work() {
        assert_eq!(
            resolve_language(Some(Language::Ja), "zh_cn", Language::En),
            Language::Ja
        );
        assert_eq!(
            resolve_language(None, "zh_tw", Language::En),
            Language::ZhHant
        );
        assert_eq!(
            resolve_language(None, "unknown", Language::ZhHans),
            Language::ZhHans
        );
        // Diagnostics fall back to English for player-only catalogs.
        assert_eq!(
            diagnostic(Language::Ja, "plugin.loaded", &[]),
            diagnostic(Language::En, "plugin.loaded", &[])
        );
        assert_eq!(player(Language::En, "missing.key"), "missing.key");
        assert_ne!(
            player_fmt(Language::En, "command.metric_set", &[("metric", "TPS")]),
            ""
        );
    }

    #[test]
    fn suggestion_filter_matches_expected_languages_without_noise() {
        let matched = |query: &str| -> Vec<Language> {
            Language::ALL
                .into_iter()
                .filter(|language| language.matches_suggestion_filter(query))
                .collect()
        };
        assert_eq!(matched("").len(), Language::COUNT);
        assert_eq!(matched("en"), vec![Language::En]);
        assert_eq!(matched("zh"), vec![Language::ZhHans, Language::ZhHant]);
        assert_eq!(matched("cn"), vec![Language::ZhHans]);
        assert_eq!(matched("tw"), vec![Language::ZhHant]);
        assert_eq!(matched("jp"), vec![Language::Ja]);
        assert_eq!(matched("简体"), vec![Language::ZhHans]);
        assert_eq!(matched("中文"), vec![Language::ZhHans, Language::ZhHant]);
        assert_eq!(matched("german"), vec![Language::De]);
    }

    #[test]
    fn replacement_values_are_not_interpreted_again() {
        let message = diagnostic(
            Language::En,
            "io",
            &[("path", "{error}"), ("error", "disk full")],
        );
        assert_eq!(message, "Unable to access {error}: disk full");
    }

    #[test]
    fn unclosed_brace_does_not_skip_subsequent_placeholder() {
        assert_eq!(apply_replacements("{a {b}", &[("b", "ok")]), "{a ok");
        assert_eq!(
            apply_replacements("err: {unclosed {name}", &[("name", "val")]),
            "err: {unclosed val"
        );
        assert_eq!(apply_replacements("{{a}}", &[("a", "X")]), "{X}");
        assert_eq!(apply_replacements("{a", &[("a", "X")]), "{a");
    }

    #[test]
    fn arabic_bidi_verbatim_zh_hans_info_and_all_20_suggestion_filters_hold() {
        assert!(player(Language::Ar, "command.empty_hint").contains("\u{200e}/tpsbar"));
        assert!(player(Language::Ar, "language.current_pinned").contains("\u{200e}/tpsbar"));

        let expected_zh_hans = [
            ("info.line_01", "感谢你下载这个插件！"),
            ("info.line_02", "但是很抱歉"),
            (
                "info.line_03",
                "如果你对这个插件抱有期待，可能会希望它由人类完成",
            ),
            ("info.line_04", "但它是纯LLM编写的"),
            ("info.line_05", "..."),
            (
                "info.line_06",
                "不过我承诺，它不含任何恶意代码（如果有，请提醒我，我会抽打LLM到它招供为止）",
            ),
            ("info.line_07", "并且能最基本地渲染出一个TPSBar"),
            ("info.line_08", "没了"),
            (
                "info.line_09",
                "虽然这里没什么令人惊叹的东西（大概永远不会），但感谢你能看这个",
            ),
            ("info.line_10", "——PING"),
            ("info.already_playing", "别急，我还没说完呢……"),
        ];
        for (key, expected) in expected_zh_hans {
            assert_eq!(player(Language::ZhHans, key), expected, "{key}");
        }

        for language in Language::ALL {
            assert!(
                language.matches_suggestion_filter(language.bcp47()),
                "bcp47 filter failed for {}",
                language.bcp47()
            );
            assert!(
                language.matches_suggestion_filter(language.native_name()),
                "native_name filter failed for {}",
                language.bcp47()
            );
        }
    }
}
