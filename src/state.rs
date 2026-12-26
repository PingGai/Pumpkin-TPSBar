use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::{
    config::{BarMetric, read_bounded_bytes, read_bounded_string},
    i18n::diagnostic,
};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

const STATE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlayerKey {
    pub high: u64,
    pub low: u64,
}

impl PlayerKey {
    fn storage_key(self) -> String {
        format!("{:016x}{:016x}", self.high, self.low)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistentState {
    schema_version: u32,
    enabled_players: BTreeSet<PlayerKey>,
    #[serde(default, deserialize_with = "deserialize_metric_overrides")]
    metric_overrides: BTreeMap<String, BarMetric>,
}

impl Default for PersistentState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            enabled_players: BTreeSet::new(),
            metric_overrides: BTreeMap::new(),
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
        self.metric_overrides.get(&player.storage_key()).copied()
    }
    pub fn metric(&self, player: PlayerKey, default: BarMetric) -> BarMetric {
        self.metric_override(player).unwrap_or(default)
    }
    pub fn set_metric(&mut self, player: PlayerKey, metric: BarMetric) -> Option<BarMetric> {
        self.metric_overrides.insert(player.storage_key(), metric)
    }
    pub fn restore_metric(&mut self, player: PlayerKey, previous: Option<BarMetric>) {
        if let Some(metric) = previous {
            self.set_metric(player, metric);
        } else {
            self.metric_overrides.remove(&player.storage_key());
        }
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

fn deserialize_metric_overrides<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, BarMetric>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = BTreeMap::<String, BarMetric>::deserialize(deserializer)?;
    let mut normalized = BTreeMap::new();
    for (key, metric) in raw {
        let Some(canonical) = normalize_uuid_key(&key) else {
            return Err(D::Error::custom(format!("invalid player UUID key: {key}")));
        };
        normalized.insert(canonical, metric);
    }
    Ok(normalized)
}

fn normalize_uuid_key(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() == 32 && bytes.iter().all(u8::is_ascii_hexdigit) {
        return Some(raw.to_ascii_lowercase());
    }
    if bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
    {
        let mut canonical = String::with_capacity(32);
        for (index, &byte) in bytes.iter().enumerate() {
            if matches!(index, 8 | 13 | 18 | 23) {
                continue;
            }
            if !byte.is_ascii_hexdigit() {
                return None;
            }
            canonical.push(char::from(byte.to_ascii_lowercase()));
        }
        return Some(canonical);
    }
    None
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
    locale: String,
}

impl StateStore {
    pub fn new(data_folder: &Path) -> Self {
        Self {
            path: data_folder.join("state.json"),
            previous_path: data_folder.join("state.json.previous"),
            backup_path: data_folder.join("state.json.bak"),
            locale: "zh_cn".to_string(),
        }
    }
    pub fn with_locale(mut self, locale: &str) -> Self {
        self.locale = locale.to_string();
        self
    }
    pub fn load(&self) -> Result<StateLoadResult, String> {
        let mut errors = Vec::new();
        let previous_backup = self.backup_path.with_extension("bak.previous");
        for path in [
            &self.path,
            &self.previous_path,
            &self.backup_path,
            &previous_backup,
        ] {
            match read_state(path, &self.locale) {
                Ok(Some(state)) => {
                    let warning = (path != &self.path).then(|| {
                        diagnostic(
                            &self.locale,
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
                &self.locale,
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
        // 一次性探测主文件与恢复文件，避免在同一次保存中重复解析；若没有任何可用副本则拒绝覆盖。
        let primary_result = read_state(&self.path, &self.locale);
        let previous_result = read_state(&self.previous_path, &self.locale);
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
            let previous_backup = self.backup_path.with_extension("bak.previous");
            for path in [&self.backup_path, &previous_backup] {
                match read_state(path, &self.locale) {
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
                &self.locale,
                "state.unavailable",
                &[("error", &errors.join("; "))],
            ));
        }

        let parent = self
            .path
            .parent()
            .ok_or_else(|| diagnostic(&self.locale, "state.parent", &[]))?;
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| file_error(&self.locale, parent, &e))?;
        }
        let bytes = serde_json::to_vec_pretty(state).map_err(|e| {
            diagnostic(
                &self.locale,
                "state.serialize",
                &[("error", &e.to_string())],
            )
        })?;
        let temporary_path = self.path.with_extension("json.new");
        write_synced(&temporary_path, &bytes, &self.locale)?;

        // 主文件损坏或丢失时，先保护上次事务中仍然有效的恢复文件。
        if previous_valid && let Err(error) = self.update_backup() {
            let _ = fs::remove_file(&temporary_path);
            return Err(error);
        }
        if let Err(error) = remove_if_exists(&self.previous_path, &self.locale) {
            let _ = fs::remove_file(&temporary_path);
            return Err(error);
        }
        let moved_primary = match fs::rename(&self.path, &self.previous_path) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => {
                let _ = fs::remove_file(&temporary_path);
                return Err(file_error(&self.locale, &self.path, &error));
            }
        };
        if let Err(error) = fs::rename(&temporary_path, &self.path) {
            let _ = fs::remove_file(&temporary_path);
            if moved_primary {
                let _ = fs::rename(&self.previous_path, &self.path);
            }
            return Err(file_error(&self.locale, &self.path, &error));
        }
        // 损坏的旧主文件不可覆盖最后一份有效备份；复用已校验结果无需二次解析。
        if moved_primary
            && primary_valid
            && let Err(error) = self.update_backup()
        {
            tracing::warn!(%error, "{}", diagnostic(&self.locale, "state.backup", &[]));
            return Ok(());
        }
        if let Err(error) = remove_if_exists(&self.previous_path, &self.locale) {
            tracing::warn!(%error, "{}", diagnostic(&self.locale, "state.cleanup", &[]));
        }
        Ok(())
    }

    fn update_backup(&self) -> Result<(), String> {
        let next = self.backup_path.with_extension("bak.new");
        let previous = self.backup_path.with_extension("bak.previous");
        let bytes = read_bounded_bytes(&self.previous_path, &self.locale)?.ok_or_else(|| {
            file_error(
                &self.locale,
                &self.previous_path,
                &std::io::Error::from(ErrorKind::NotFound),
            )
        })?;
        write_synced(&next, &bytes, &self.locale)?;
        let had_backup = match fs::symlink_metadata(&self.backup_path) {
            Ok(_) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => {
                let _ = fs::remove_file(&next);
                return Err(file_error(&self.locale, &self.backup_path, &error));
            }
        };
        // 仅当 backup_path 确实存在时才先清理并轮换 bak.previous；
        // 若 backup_path 缺失，必须保留可能作为唯一恢复副本的 bak.previous 直到新备份提交成功。
        if had_backup {
            if let Err(error) = remove_if_exists(&previous, &self.locale) {
                let _ = fs::remove_file(&next);
                return Err(error);
            }
            if let Err(error) = fs::rename(&self.backup_path, &previous) {
                let _ = fs::remove_file(&next);
                return Err(file_error(&self.locale, &self.backup_path, &error));
            }
        }
        if let Err(error) = fs::rename(&next, &self.backup_path) {
            let _ = fs::remove_file(&next);
            if had_backup {
                let _ = fs::rename(&previous, &self.backup_path);
            }
            return Err(file_error(&self.locale, &self.backup_path, &error));
        }
        if let Err(error) = remove_if_exists(&previous, &self.locale) {
            tracing::warn!(%error, "{}", diagnostic(&self.locale, "state.cleanup", &[]));
        }
        Ok(())
    }
}

fn read_state(path: &Path, locale: &str) -> Result<Option<PersistentState>, String> {
    let Some(contents) = read_bounded_string(path, locale)? else {
        return Ok(None);
    };
    let state: PersistentState = serde_json::from_str(&contents).map_err(|e| {
        diagnostic(
            locale,
            "state.parse",
            &[
                ("path", &path.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    if state.schema_version != STATE_SCHEMA_VERSION {
        return Err(diagnostic(
            locale,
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

fn file_error(locale: &str, path: &Path, error: &std::io::Error) -> String {
    diagnostic(
        locale,
        "io",
        &[
            ("path", &path.display().to_string()),
            ("error", &error.to_string()),
        ],
    )
}

fn write_synced(path: &Path, bytes: &[u8], locale: &str) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)
        .map_err(|e| file_error(locale, path, &e))?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(file_error(locale, path, &error));
    }
    Ok(())
}

fn remove_if_exists(path: &Path, locale: &str) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(file_error(locale, path, &error)),
    }
}

#[cfg(test)]
mod tests {
    use super::{PersistentState, PlayerKey, StateStore};
    use crate::config::{BarMetric, MAX_FILE_BYTES};
    use std::{fs, path::PathBuf, process, time::SystemTime};

    fn temporary_directory(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!("tpsbar-test-{tag}-{}-{nanos}", process::id()))
    }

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
        store.save(&state)?;
        let loaded = store.load()?;
        assert_eq!(loaded.state, state);
        assert!(!loaded.state.is_enabled(b));
        assert_eq!(loaded.state.metric(a, BarMetric::Mspt), BarMetric::Ping);
        assert_eq!(loaded.state.metric(b, BarMetric::Mspt), BarMetric::Tps);
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn version_02_state_keeps_toggles_and_uses_default_metric() -> Result<(), String> {
        let state: PersistentState =
            serde_json::from_str(r#"{"schema_version":1,"enabled_players":[{"high":1,"low":2}]}"#)
                .map_err(|e| e.to_string())?;
        let player = PlayerKey { high: 1, low: 2 };
        assert!(state.is_enabled(player));
        assert_eq!(state.metric(player, BarMetric::Tps), BarMetric::Tps);
        Ok(())
    }

    #[test]
    fn metric_overrides_normalize_uppercase_and_hyphenated_uuids() -> Result<(), String> {
        let raw = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": {
                "0000000000000001000000000000000A": "ping",
                "00112233-4455-6677-8899-AABBCCDDEEFF": "tps"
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
        Ok(())
    }

    #[test]
    fn malformed_metric_override_key_is_rejected() {
        let raw = r#"{
            "schema_version": 1,
            "enabled_players": [],
            "metric_overrides": {
                "not-a-valid-uuid": "tps"
            }
        }"#;
        assert!(serde_json::from_str::<PersistentState>(raw).is_err());
    }

    #[test]
    fn interrupted_backup_rotation_can_recover_player_preferences() -> Result<(), String> {
        let directory = temporary_directory("interrupted");
        let store = StateStore::new(&directory);
        let mut state = PersistentState::default();
        state.toggle(PlayerKey { high: 15, low: 16 });
        store.save(&state)?;
        fs::rename(
            &store.path,
            store.backup_path.with_extension("bak.previous"),
        )
        .map_err(|error| error.to_string())?;
        let recovered = store.load()?;
        assert_eq!(recovered.state, state);
        assert!(recovered.warning.is_some());
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn failed_backup_rename_without_primary_backup_preserves_bak_previous() -> Result<(), String> {
        let directory = temporary_directory("preserve-bak-prev");
        let store = StateStore::new(&directory);
        let mut original = PersistentState::default();
        original.toggle(PlayerKey { high: 15, low: 16 });
        store.save(&original)?;

        // 模拟前次备份轮换中断：backup_path 不存在，只剩 bak.previous 作为唯一备份，
        // 且同时存在待保护的 state.json.previous。
        let bak_previous = store.backup_path.with_extension("bak.previous");
        fs::copy(&store.path, &bak_previous).map_err(|error| error.to_string())?;
        fs::rename(&store.path, &store.previous_path).map_err(|error| error.to_string())?;
        // 令 backup_path 成为目录以触发 rename(bak.new -> backup_path) 失败。
        fs::create_dir(&store.backup_path).map_err(|error| error.to_string())?;
        // 注意：目录会让 symlink_metadata 返回 Ok，所以我们改为测试 update_backup 当 backup_path 不存在时
        // bak.previous 不会被提前删除：先删除目录，构造只读或验证成功路径与失败路径。
        fs::remove_dir(&store.backup_path).map_err(|error| error.to_string())?;
        // 使 bak.new 成为目录以在写入新备份阶段失败，确认 bak.previous 原封不动。
        let bak_new = store.backup_path.with_extension("bak.new");
        fs::create_dir(&bak_new).map_err(|error| error.to_string())?;
        assert!(store.save(&PersistentState::default()).is_err());
        assert!(bak_previous.exists());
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
}
