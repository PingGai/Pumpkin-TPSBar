//! Per-player preference state and crash-safe atomic JSON persistence.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    config::BarMetric,
    i18n::{Language, diagnostic},
    storage::{
        MAX_FILE_BYTES, file_too_large_error, io_error, read_bounded_bytes, read_bounded_string,
        remove_if_exists, write_synced,
    },
};

const STATE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlayerKey {
    pub high: u64,
    pub low: u64,
}

impl PlayerKey {
    fn to_canonical_hex(self) -> String {
        format!("{:016x}{:016x}", self.high, self.low)
    }

    fn from_uuid_str(raw: &str) -> Option<Self> {
        let bytes = raw.as_bytes();
        let hyphenated = match bytes.len() {
            32 => false,
            36 if bytes[8] == b'-'
                && bytes[13] == b'-'
                && bytes[18] == b'-'
                && bytes[23] == b'-' =>
            {
                true
            }
            _ => return None,
        };
        let mut value: u128 = 0;
        for (index, &byte) in bytes.iter().enumerate() {
            if hyphenated && matches!(index, 8 | 13 | 18 | 23) {
                continue;
            }
            let nibble = parse_hex_nibble(byte)?;
            value = (value << 4) | u128::from(nibble);
        }
        #[allow(clippy::cast_possible_truncation)]
        let low = value as u64;
        Some(Self {
            high: (value >> 64) as u64,
            low,
        })
    }
}

const fn parse_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistentState {
    schema_version: u32,
    enabled_players: BTreeSet<PlayerKey>,
    #[serde(default, with = "uuid_metric_map")]
    metric_overrides: BTreeMap<PlayerKey, BarMetric>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        with = "uuid_language_map"
    )]
    language_overrides: BTreeMap<PlayerKey, Language>,
}

impl Default for PersistentState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            enabled_players: BTreeSet::new(),
            metric_overrides: BTreeMap::new(),
            language_overrides: BTreeMap::new(),
        }
    }
}

impl PersistentState {
    pub fn is_enabled(&self, player: PlayerKey) -> bool {
        self.enabled_players.contains(&player)
    }

    pub fn has_enabled_players(&self) -> bool {
        !self.enabled_players.is_empty()
    }

    pub fn metric_override(&self, player: PlayerKey) -> Option<BarMetric> {
        self.metric_overrides.get(&player).copied()
    }

    pub fn metric(&self, player: PlayerKey, default: BarMetric) -> BarMetric {
        self.metric_override(player).unwrap_or(default)
    }

    pub fn set_metric(&mut self, player: PlayerKey, metric: BarMetric) -> Option<BarMetric> {
        self.metric_overrides.insert(player, metric)
    }

    pub fn restore_metric(&mut self, player: PlayerKey, previous: Option<BarMetric>) {
        if let Some(metric) = previous {
            self.metric_overrides.insert(player, metric);
        } else {
            self.metric_overrides.remove(&player);
        }
    }

    pub fn language_override(&self, player: PlayerKey) -> Option<Language> {
        self.language_overrides.get(&player).copied()
    }

    pub fn set_language(
        &mut self,
        player: PlayerKey,
        language: Option<Language>,
    ) -> Option<Language> {
        match language {
            Some(language) => self.language_overrides.insert(player, language),
            None => self.language_overrides.remove(&player),
        }
    }

    pub fn restore_language(&mut self, player: PlayerKey, previous: Option<Language>) {
        let _ = self.set_language(player, previous);
    }

    pub fn toggle(&mut self, player: PlayerKey) -> bool {
        if self.enabled_players.remove(&player) {
            false
        } else {
            self.enabled_players.insert(player);
            true
        }
    }
}

fn deserialize_uuid_map<'de, D, RawV, V, F>(
    deserializer: D,
    convert: F,
) -> Result<BTreeMap<PlayerKey, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    RawV: serde::Deserialize<'de>,
    F: Fn(&str, RawV) -> Result<V, String>,
{
    use std::{fmt, marker::PhantomData};

    use serde::de::{Error as _, MapAccess, Visitor};

    struct UuidMapVisitor<RawV, V, F> {
        convert: F,
        _marker: PhantomData<fn() -> (RawV, V)>,
    }

    impl<'de, RawV, V, F> Visitor<'de> for UuidMapVisitor<RawV, V, F>
    where
        RawV: serde::Deserialize<'de>,
        F: Fn(&str, RawV) -> Result<V, String>,
    {
        type Value = BTreeMap<PlayerKey, V>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map keyed by player UUID strings")
        }

        fn visit_map<M>(self, mut access: M) -> Result<Self::Value, M::Error>
        where
            M: MapAccess<'de>,
        {
            let mut normalized = BTreeMap::new();
            while let Some((key, raw_value)) = access.next_entry::<String, RawV>()? {
                let Some(player) = PlayerKey::from_uuid_str(&key) else {
                    return Err(M::Error::custom(format!("invalid player UUID key: {key}")));
                };
                let value = (self.convert)(&key, raw_value).map_err(M::Error::custom)?;
                if normalized.insert(player, value).is_some() {
                    return Err(M::Error::custom(format!(
                        "duplicate player UUID key: {key}"
                    )));
                }
            }
            Ok(normalized)
        }
    }

    deserializer.deserialize_map(UuidMapVisitor {
        convert,
        _marker: PhantomData,
    })
}

mod uuid_metric_map {
    use std::collections::BTreeMap;

    use serde::{Deserializer, Serializer, ser::SerializeMap};

    use super::{PlayerKey, deserialize_uuid_map};
    use crate::config::BarMetric;

    pub fn serialize<S>(
        map: &BTreeMap<PlayerKey, BarMetric>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut entries = serializer.serialize_map(Some(map.len()))?;
        for (&player, metric) in map {
            entries.serialize_entry(&player.to_canonical_hex(), metric)?;
        }
        entries.end()
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<BTreeMap<PlayerKey, BarMetric>, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_uuid_map(deserializer, |_, metric: BarMetric| Ok(metric))
    }
}

mod uuid_language_map {
    use std::collections::BTreeMap;

    use serde::{Deserializer, Serializer, ser::SerializeMap};

    use super::{PlayerKey, deserialize_uuid_map};
    use crate::i18n::{Language, parse_locale};

    pub fn serialize<S>(
        map: &BTreeMap<PlayerKey, Language>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut entries = serializer.serialize_map(Some(map.len()))?;
        for (&player, &language) in map {
            entries.serialize_entry(&player.to_canonical_hex(), language.bcp47())?;
        }
        entries.end()
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<BTreeMap<PlayerKey, Language>, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_uuid_map(deserializer, |key, locale: String| {
            parse_locale(&locale)
                .ok_or_else(|| format!("invalid language override for {key}: {locale}"))
        })
    }
}

pub struct StateLoadResult {
    pub state: PersistentState,
    pub warning: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StateStore {
    path: PathBuf,
    previous_path: PathBuf,
    backup_path: PathBuf,
    previous_backup_path: PathBuf,
    language: Language,
}

impl StateStore {
    pub fn new(data_folder: &Path) -> Self {
        Self {
            path: data_folder.join("state.json"),
            previous_path: data_folder.join("state.json.previous"),
            backup_path: data_folder.join("state.json.bak"),
            previous_backup_path: data_folder.join("state.json.bak.previous"),
            language: Language::En,
        }
    }

    pub const fn with_language(mut self, language: Language) -> Self {
        self.language = language;
        self
    }

    fn recovery_paths(&self) -> [&Path; 4] {
        [
            &self.path,
            &self.previous_path,
            &self.backup_path,
            &self.previous_backup_path,
        ]
    }

    pub fn load(&self) -> Result<StateLoadResult, String> {
        let mut errors = Vec::new();
        for path in self.recovery_paths() {
            match read_state(path, self.language) {
                Ok(Some(state)) => {
                    let warning = (path != self.path.as_path()).then(|| {
                        diagnostic(
                            self.language,
                            "state.recovered",
                            &[("path", &path.display().to_string())],
                        )
                    });
                    return Ok(StateLoadResult { state, warning });
                }
                Ok(None) => {}
                Err(error) => errors.push(error),
            }
        }
        if !errors.is_empty() {
            return Err(diagnostic(
                self.language,
                "state.unavailable",
                &[("error", &errors.join("; "))],
            ));
        }
        Ok(StateLoadResult {
            state: PersistentState::default(),
            warning: None,
        })
    }

    pub fn save(&self, state: &PersistentState) -> Result<(), String> {
        // Probe existing files once per save; refuse to overwrite if every existing copy is corrupt.
        let primary_result = read_state(&self.path, self.language);
        let previous_result = read_state(&self.previous_path, self.language);
        let primary_valid = matches!(primary_result, Ok(Some(_)));
        let previous_valid = matches!(previous_result, Ok(Some(_)));
        let mut has_usable = primary_valid || previous_valid;
        let mut errors = Vec::new();
        if let Err(error) = primary_result {
            errors.push(error);
        }
        if let Err(error) = previous_result {
            errors.push(error);
        }
        if !has_usable {
            for path in [&self.backup_path, &self.previous_backup_path] {
                match read_state(path, self.language) {
                    Ok(Some(_)) => {
                        has_usable = true;
                        break;
                    }
                    Ok(None) => {}
                    Err(error) => errors.push(error),
                }
            }
        }
        if !has_usable && !errors.is_empty() {
            return Err(diagnostic(
                self.language,
                "state.unavailable",
                &[("error", &errors.join("; "))],
            ));
        }

        let parent = self
            .path
            .parent()
            .ok_or_else(|| diagnostic(self.language, "state.parent", &[]))?;
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| io_error(parent, &error, self.language))?;
        }
        let bytes = serde_json::to_vec_pretty(state).map_err(|error| {
            diagnostic(
                self.language,
                "state.serialize",
                &[("error", &error.to_string())],
            )
        })?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(file_too_large_error(&self.path, self.language));
        }
        let temporary_path = self.path.with_extension("json.new");
        write_synced(&temporary_path, &bytes, self.language)?;

        // Preserve any valid recovery file from an interrupted transaction before rotating it out.
        if previous_valid && let Err(error) = self.update_backup() {
            let _ = fs::remove_file(&temporary_path);
            return Err(error);
        }
        if let Err(error) = remove_if_exists(&self.previous_path, self.language) {
            let _ = fs::remove_file(&temporary_path);
            return Err(error);
        }
        let moved_primary = match fs::rename(&self.path, &self.previous_path) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => {
                let _ = fs::remove_file(&temporary_path);
                return Err(io_error(&self.path, &error, self.language));
            }
        };
        if let Err(error) = fs::rename(&temporary_path, &self.path) {
            let _ = fs::remove_file(&temporary_path);
            if moved_primary {
                let _ = fs::rename(&self.previous_path, &self.path);
            }
            return Err(io_error(&self.path, &error, self.language));
        }
        // Only rotate a previously valid primary copy into the backup slot.
        if moved_primary
            && primary_valid
            && let Err(error) = self.update_backup()
        {
            tracing::warn!(
                "{}: {error}",
                diagnostic(self.language, "state.backup", &[])
            );
            return Ok(());
        }
        if let Err(error) = remove_if_exists(&self.previous_path, self.language) {
            tracing::warn!(
                "{}: {error}",
                diagnostic(self.language, "state.cleanup", &[])
            );
        }
        Ok(())
    }

    fn update_backup(&self) -> Result<(), String> {
        let next = self.backup_path.with_extension("bak.new");
        let bytes = read_bounded_bytes(&self.previous_path, self.language)?.ok_or_else(|| {
            io_error(
                &self.previous_path,
                &std::io::Error::from(ErrorKind::NotFound),
                self.language,
            )
        })?;
        write_synced(&next, &bytes, self.language)?;
        let had_backup = match fs::symlink_metadata(&self.backup_path) {
            Ok(_) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => {
                let _ = fs::remove_file(&next);
                return Err(io_error(&self.backup_path, &error, self.language));
            }
        };
        // Only clear bak.previous when a live backup_path exists to replace it; otherwise
        // keep bak.previous intact as the last recovery copy until the new backup commits.
        if had_backup {
            if let Err(error) = remove_if_exists(&self.previous_backup_path, self.language) {
                let _ = fs::remove_file(&next);
                return Err(error);
            }
            if let Err(error) = fs::rename(&self.backup_path, &self.previous_backup_path) {
                let _ = fs::remove_file(&next);
                return Err(io_error(&self.backup_path, &error, self.language));
            }
        }
        if let Err(error) = fs::rename(&next, &self.backup_path) {
            let _ = fs::remove_file(&next);
            if had_backup {
                let _ = fs::rename(&self.previous_backup_path, &self.backup_path);
            }
            return Err(io_error(&self.backup_path, &error, self.language));
        }
        if let Err(error) = remove_if_exists(&self.previous_backup_path, self.language) {
            tracing::warn!(
                "{}: {error}",
                diagnostic(self.language, "state.cleanup", &[])
            );
        }
        Ok(())
    }
}

fn read_state(path: &Path, language: Language) -> Result<Option<PersistentState>, String> {
    let Some(contents) = read_bounded_string(path, language)? else {
        return Ok(None);
    };
    let state: PersistentState = serde_json::from_str(&contents).map_err(|error| {
        diagnostic(
            language,
            "state.parse",
            &[
                ("path", &path.display().to_string()),
                ("error", &error.to_string()),
            ],
        )
    })?;
    if state.schema_version != STATE_SCHEMA_VERSION {
        return Err(diagnostic(
            language,
            "state.schema",
            &[
                ("path", &path.display().to_string()),
                ("actual", &state.schema_version.to_string()),
                ("expected", &STATE_SCHEMA_VERSION.to_string()),
            ],
        ));
    }
    Ok(Some(state))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{PersistentState, PlayerKey, StateStore};
    use crate::{
        config::BarMetric,
        i18n::Language,
        storage::{MAX_FILE_BYTES, temporary_directory},
    };

    #[test]
    fn preferences_are_personal_and_survive_restart() -> Result<(), String> {
        let directory = temporary_directory("personal");
        let store = StateStore::new(&directory);
        let a = PlayerKey { high: 1, low: 2 };
        let b = PlayerKey { high: 1, low: 3 };
        let mut state = PersistentState::default();
        assert!(!state.is_enabled(a));
        assert!(state.toggle(a));
        state.set_metric(a, BarMetric::Ping);
        state.set_metric(b, BarMetric::Tps);
        state.set_language(a, Some(Language::ZhHant));
        state.set_language(b, Some(Language::Ja));
        store.save(&state)?;
        let loaded = store.load()?;
        assert_eq!(loaded.state, state);
        assert!(!loaded.state.is_enabled(b));
        assert_eq!(loaded.state.metric(a, BarMetric::Mspt), BarMetric::Ping);
        assert_eq!(loaded.state.metric(b, BarMetric::Mspt), BarMetric::Tps);
        assert_eq!(loaded.state.language_override(a), Some(Language::ZhHant));
        assert_eq!(loaded.state.language_override(b), Some(Language::Ja));
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn language_override_auto_removes_entry_and_omits_empty_field() -> Result<(), String> {
        let player = PlayerKey { high: 5, low: 6 };
        let mut state = PersistentState::default();
        assert_eq!(state.set_language(player, Some(Language::De)), None);
        assert_eq!(state.language_override(player), Some(Language::De));
        let with_lang = serde_json::to_string(&state).map_err(|e| e.to_string())?;
        assert!(with_lang.contains("\"language_overrides\""));
        assert!(with_lang.contains("\"de\""));

        let previous = state.set_language(player, None);
        assert_eq!(previous, Some(Language::De));
        assert_eq!(state.language_override(player), None);
        let without_lang = serde_json::to_string(&state).map_err(|e| e.to_string())?;
        assert!(!without_lang.contains("language_overrides"));

        state.restore_language(player, previous);
        assert_eq!(state.language_override(player), Some(Language::De));
        Ok(())
    }

    #[test]
    fn version_02_state_keeps_toggles_and_uses_defaults() -> Result<(), String> {
        let state: PersistentState =
            serde_json::from_str(r#"{"schema_version":1,"enabled_players":[{"high":1,"low":2}]}"#)
                .map_err(|e| e.to_string())?;
        let player = PlayerKey { high: 1, low: 2 };
        assert!(state.is_enabled(player));
        assert_eq!(state.metric(player, BarMetric::Tps), BarMetric::Tps);
        assert_eq!(state.language_override(player), None);
        Ok(())
    }

    #[test]
    fn overrides_normalize_uppercase_hyphenated_uuids_and_legacy_locales() -> Result<(), String> {
        let raw = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": {
                "0000000000000001000000000000000A": "ping",
                "00112233-4455-6677-8899-AABBCCDDEEFF": "tps"
            },
            "language_overrides": {
                "0000000000000001000000000000000A": "zh_cn",
                "00112233-4455-6677-8899-AABBCCDDEEFF": "en_us"
            }
        }"#;
        let state: PersistentState = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        let player_a = PlayerKey { high: 1, low: 0xA };
        let player_b = PlayerKey {
            high: 0x0011_2233_4455_6677,
            low: 0x8899_aabb_ccdd_eeff,
        };
        assert_eq!(state.metric_override(player_a), Some(BarMetric::Ping));
        assert_eq!(state.metric_override(player_b), Some(BarMetric::Tps));
        assert_eq!(state.language_override(player_a), Some(Language::ZhHans));
        assert_eq!(state.language_override(player_b), Some(Language::En));
        Ok(())
    }

    #[test]
    fn duplicate_normalized_uuid_keys_are_rejected() {
        let dup_metric_case_hyphen = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": {
                "00000000-0000-0001-0000-00000000000a": "ping",
                "0000000000000001000000000000000A": "tps"
            }
        }"#;
        let err = serde_json::from_str::<PersistentState>(dup_metric_case_hyphen).err();
        assert!(err.is_some_and(|e| e.to_string().contains("duplicate player UUID key")));

        let dup_metric_exact = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": {
                "0000000000000001000000000000000a": "ping",
                "0000000000000001000000000000000a": "mspt"
            }
        }"#;
        assert!(serde_json::from_str::<PersistentState>(dup_metric_exact).is_err());

        let dup_lang_case_hyphen = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "language_overrides": {
                "00000000-0000-0001-0000-00000000000a": "en",
                "0000000000000001000000000000000A": "zh-Hans"
            }
        }"#;
        let err = serde_json::from_str::<PersistentState>(dup_lang_case_hyphen).err();
        assert!(err.is_some_and(|e| e.to_string().contains("duplicate player UUID key")));
    }

    #[test]
    fn malformed_override_keys_or_locales_are_rejected() {
        let bad_uuid = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": { "not-a-valid-uuid": "tps" }
        }"#;
        assert!(serde_json::from_str::<PersistentState>(bad_uuid).is_err());

        let bad_locale = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "language_overrides": { "0000000000000001000000000000000a": "xx_yy" }
        }"#;
        assert!(serde_json::from_str::<PersistentState>(bad_locale).is_err());
    }

    #[test]
    fn interrupted_backup_rotation_can_recover_player_preferences() -> Result<(), String> {
        let directory = temporary_directory("interrupted");
        let store = StateStore::new(&directory);
        let mut state = PersistentState::default();
        state.toggle(PlayerKey { high: 15, low: 16 });
        store.save(&state)?;
        fs::rename(&store.path, &store.previous_backup_path).map_err(|error| error.to_string())?;
        let recovered = store.load()?;
        assert_eq!(recovered.state, state);
        assert!(recovered.warning.is_some());
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn failed_backup_write_without_primary_backup_preserves_bak_previous() -> Result<(), String> {
        let directory = temporary_directory("preserve-bak-prev");
        let store = StateStore::new(&directory);
        let mut original = PersistentState::default();
        original.toggle(PlayerKey { high: 15, low: 16 });
        store.save(&original)?;

        // Simulate an interrupted backup rotation: backup_path is missing while bak.previous
        // holds the sole backup and state.json.previous holds the pending recovery copy.
        fs::copy(&store.path, &store.previous_backup_path).map_err(|error| error.to_string())?;
        fs::rename(&store.path, &store.previous_path).map_err(|error| error.to_string())?;
        // Block bak.new creation with a directory so backup writing fails before rotation.
        fs::create_dir(store.backup_path.with_extension("bak.new"))
            .map_err(|error| error.to_string())?;
        assert!(store.save(&PersistentState::default()).is_err());
        assert!(store.previous_backup_path.exists());
        assert!(!store.path.with_extension("json.new").exists());
        assert_eq!(store.load()?.state, original);

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn corrupt_state_without_recovery_is_not_overwritten() -> Result<(), String> {
        let directory = temporary_directory("corrupt");
        let store = StateStore::new(&directory);
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        fs::write(&store.path, "broken player preferences").map_err(|error| error.to_string())?;
        let original = fs::read(&store.path).map_err(|error| error.to_string())?;
        assert!(store.load().is_err());
        assert!(store.save(&PersistentState::default()).is_err());
        assert_eq!(fs::read(&store.path).ok(), Some(original));
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn oversized_state_file_is_rejected_and_falls_back_to_backup() -> Result<(), String> {
        let directory = temporary_directory("oversized-state");
        let store = StateStore::new(&directory);
        let mut expected = PersistentState::default();
        expected.toggle(PlayerKey { high: 42, low: 99 });
        store.save(&expected)?;
        fs::copy(&store.path, &store.backup_path).map_err(|error| error.to_string())?;
        fs::write(&store.path, vec![b' '; MAX_FILE_BYTES + 1])
            .map_err(|error| error.to_string())?;

        let loaded = store.load()?;
        assert_eq!(loaded.state, expected);
        assert!(loaded.warning.is_some());
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn rolling_back_an_unset_metric_restores_default_behavior() {
        let mut state = PersistentState::default();
        let player = PlayerKey { high: 1, low: 2 };
        let previous = state.set_metric(player, BarMetric::Ping);
        state.restore_metric(player, previous);
        assert_eq!(state.metric(player, BarMetric::Tps), BarMetric::Tps);
    }

    #[test]
    fn corrupt_primary_does_not_replace_good_backup() -> Result<(), String> {
        let directory = temporary_directory("good-backup");
        let store = StateStore::new(&directory);
        let mut state = PersistentState::default();
        state.set_metric(PlayerKey { high: 1, low: 2 }, BarMetric::Ping);
        store.save(&state)?;
        fs::copy(&store.path, &store.backup_path).map_err(|e| e.to_string())?;
        fs::write(&store.path, "broken").map_err(|e| e.to_string())?;
        assert_eq!(store.load()?.state, state);
        store.save(&state)?;
        assert_eq!(
            fs::read(&store.path).ok(),
            fs::read(&store.backup_path).ok()
        );
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn failed_backup_write_preserves_existing_backup_and_recovery() -> Result<(), String> {
        let directory = temporary_directory("failed-backup");
        let store = StateStore::new(&directory);
        let state = PersistentState::default();
        store.save(&state)?;
        fs::copy(&store.path, &store.backup_path).map_err(|error| error.to_string())?;
        fs::rename(&store.path, &store.previous_path).map_err(|error| error.to_string())?;
        let old_backup = fs::read(&store.backup_path).map_err(|error| error.to_string())?;
        fs::create_dir(store.backup_path.with_extension("bak.new"))
            .map_err(|error| error.to_string())?;
        assert!(store.save(&state).is_err());
        assert_eq!(fs::read(&store.backup_path).ok(), Some(old_backup));
        assert!(!store.path.with_extension("json.new").exists());
        assert_eq!(store.load()?.state, state);
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn recovery_file_is_protected_before_a_new_save() -> Result<(), String> {
        let directory = temporary_directory("recovery");
        let store = StateStore::new(&directory);
        let state = PersistentState::default();
        store.save(&state)?;
        fs::rename(&store.path, &store.previous_path).map_err(|e| e.to_string())?;
        assert!(store.load()?.warning.is_some());
        store.save(&state)?;
        assert!(store.backup_path.exists());
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn save_rejects_oversized_serialized_state_and_preserves_existing_files() -> Result<(), String>
    {
        let directory = temporary_directory("save-oversized");
        let store = StateStore::new(&directory);
        let mut original = PersistentState::default();
        original.toggle(PlayerKey { high: 1, low: 2 });
        store.save(&original)?;
        fs::copy(&store.path, &store.backup_path).map_err(|error| error.to_string())?;
        let original_primary = fs::read(&store.path).map_err(|error| error.to_string())?;
        let original_backup = fs::read(&store.backup_path).map_err(|error| error.to_string())?;

        let mut oversized = PersistentState::default();
        for low in 0..30_000_u64 {
            oversized.toggle(PlayerKey { high: 0, low });
        }
        let Err(error) = store.save(&oversized) else {
            return Err("expected oversized state save error".to_string());
        };
        assert!(error.contains(&MAX_FILE_BYTES.to_string()));
        assert!(!store.path.with_extension("json.new").exists());
        assert_eq!(fs::read(&store.path).ok(), Some(original_primary));
        assert_eq!(fs::read(&store.backup_path).ok(), Some(original_backup));
        assert_eq!(store.load()?.state, original);

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn schema_forward_compat_and_invalid_variants_behave_as_expected() -> Result<(), String> {
        let with_extra = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "future_field": { "ignored": true },
            "language_overrides": {
                "0000000000000001000000000000000a": "  ZH_TW  ",
                "0000000000000001000000000000000b": "PT_BR"
            }
        }"#;
        let state: PersistentState =
            serde_json::from_str(with_extra).map_err(|error| error.to_string())?;
        assert_eq!(
            state.language_override(PlayerKey { high: 1, low: 0xA }),
            Some(Language::ZhHant)
        );
        assert_eq!(
            state.language_override(PlayerKey { high: 1, low: 0xB }),
            Some(Language::Pt)
        );

        let bad_metric = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": { "0000000000000001000000000000000a": "fps" }
        }"#;
        assert!(serde_json::from_str::<PersistentState>(bad_metric).is_err());

        for bad_schema in [0, 2] {
            let directory = temporary_directory(&format!("bad-schema-{bad_schema}"));
            let store = StateStore::new(&directory);
            fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            fs::write(
                &store.path,
                format!(r#"{{"schema_version":{bad_schema},"enabled_players":[]}}"#),
            )
            .map_err(|error| error.to_string())?;
            assert!(store.load().is_err());
            let _ = fs::remove_dir_all(directory);
        }
        Ok(())
    }

    #[test]
    fn corrupted_backup_with_healthy_primary_loads_and_repairs_backup() -> Result<(), String> {
        let directory = temporary_directory("repair-bak");
        let store = StateStore::new(&directory);
        let mut first = PersistentState::default();
        first.toggle(PlayerKey { high: 3, low: 4 });
        store.save(&first)?;
        fs::write(&store.backup_path, "corrupt backup").map_err(|error| error.to_string())?;

        let loaded = store.load()?;
        assert_eq!(loaded.warning, None);
        assert_eq!(loaded.state, first);

        let mut second = first.clone();
        second.set_language(PlayerKey { high: 3, low: 4 }, Some(Language::En));
        store.save(&second)?;

        let backup_raw =
            fs::read_to_string(&store.backup_path).map_err(|error| error.to_string())?;
        let backup_state: PersistentState =
            serde_json::from_str(&backup_raw).map_err(|error| error.to_string())?;
        assert_eq!(backup_state, first);
        assert_eq!(store.load()?.state, second);

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn exact_max_file_bytes_state_loads_while_one_byte_over_fails() -> Result<(), String> {
        let directory = temporary_directory("exact-limit");
        let store = StateStore::new(&directory);
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;

        let base = br#"{"schema_version":1,"enabled_players":[]}"#;
        let mut exact = base.to_vec();
        exact.resize(MAX_FILE_BYTES, b' ');
        fs::write(&store.path, &exact).map_err(|error| error.to_string())?;
        let loaded = store.load()?;
        assert_eq!(loaded.warning, None);
        assert_eq!(loaded.state, PersistentState::default());

        exact.push(b' ');
        fs::write(&store.path, &exact).map_err(|error| error.to_string())?;
        assert!(store.load().is_err());

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }
}
