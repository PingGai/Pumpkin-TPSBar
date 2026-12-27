//! Plugin runtime lifecycle, shared preference state, and sub-module coordination.

pub mod bossbar;
pub mod info;

use std::sync::{Arc, Mutex, MutexGuard};

use pumpkin_plugin_api::{player::Player, scheduler, uuid::Uuid};

use crate::{
    config::{BarMetric, Config},
    i18n::{Language, diagnostic, parse_locale, resolve_language},
    state::{PersistentState, PlayerKey, StateStore},
};

pub const PERMISSION_ALL: &str = "tpsbar:command";
pub const PERMISSION_USE: &str = "tpsbar:command.use";
pub const PERMISSION_TOGGLE: &str = "tpsbar:command.toggle";
pub const PERMISSION_LANGUAGE: &str = "tpsbar:command.language";
pub const PERMISSION_HELP: &str = "tpsbar:command.help";
pub const PERMISSION_INFO: &str = "tpsbar:command.info";

pub use bossbar::{
    join_player, refresh_all, refresh_player_verified, remove_bar_for_player, schedule_reattach,
};

pub type SharedRuntime = Arc<Mutex<RuntimeSlot>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationError {
    Unavailable,
    SaveFailed,
}

pub struct RuntimeSlot {
    active: Option<ActiveRuntime>,
}

pub(crate) struct ActiveRuntime {
    pub(crate) config: Arc<Config>,
    pub(crate) fallback_language: Language,
    pub(crate) persistent_state: PersistentState,
    state_store: StateStore,
    needs_recovery_flush: bool,
    pub(crate) bossbars: bossbar::BossBarManager,
    pub(crate) info: info::InfoPlaybackManager,
}

impl RuntimeSlot {
    const fn empty() -> Self {
        Self { active: None }
    }

    pub fn activate(
        &mut self,
        config: Config,
        persistent_state: PersistentState,
        state_store: StateStore,
        needs_recovery_flush: bool,
    ) {
        let fallback_language = config.fallback_language();
        self.active = Some(ActiveRuntime {
            config: Arc::new(config),
            fallback_language,
            persistent_state,
            state_store,
            needs_recovery_flush,
            bossbars: bossbar::BossBarManager::new(),
            info: info::InfoPlaybackManager::default(),
        });
    }

    pub const fn is_ready(&self) -> bool {
        self.active.is_some()
    }

    pub fn fallback_language(&self) -> Language {
        self.active
            .as_ref()
            .map_or(Language::En, |active| active.fallback_language)
    }

    pub fn resolve_player_language(&self, key: PlayerKey, client_locale: &str) -> Language {
        match &self.active {
            Some(active) => resolve_language(
                active.persistent_state.language_override(key),
                client_locale,
                active.fallback_language,
            ),
            None => parse_locale(client_locale).unwrap_or(Language::En),
        }
    }

    pub fn player_language_override(&self, key: PlayerKey) -> Option<Language> {
        self.active
            .as_ref()
            .and_then(|active| active.persistent_state.language_override(key))
    }

    pub fn toggle_player(&mut self, key: PlayerKey) -> Result<bool, MutationError> {
        let active = self.active.as_mut().ok_or(MutationError::Unavailable)?;
        let enabled = active.persistent_state.toggle(key);
        if let Err(error) = active.state_store.save(&active.persistent_state) {
            let _ = active.persistent_state.toggle(key);
            tracing::warn!(
                "{}: {error}",
                diagnostic(active.fallback_language, "state.save_failed", &[])
            );
            return Err(MutationError::SaveFailed);
        }
        active.needs_recovery_flush = false;
        Ok(enabled)
    }

    pub fn set_player_metric(
        &mut self,
        key: PlayerKey,
        metric: BarMetric,
    ) -> Result<bool, MutationError> {
        let active = self.active.as_mut().ok_or(MutationError::Unavailable)?;
        if active.persistent_state.metric_override(key) != Some(metric) {
            let previous = active.persistent_state.set_metric(key, metric);
            if let Err(error) = active.state_store.save(&active.persistent_state) {
                active.persistent_state.restore_metric(key, previous);
                tracing::warn!(
                    "{}: {error}",
                    diagnostic(active.fallback_language, "state.save_failed", &[])
                );
                return Err(MutationError::SaveFailed);
            }
            active.needs_recovery_flush = false;
        }
        Ok(active.persistent_state.is_enabled(key))
    }

    pub fn set_player_language(
        &mut self,
        key: PlayerKey,
        language: Option<Language>,
    ) -> Result<(), MutationError> {
        let active = self.active.as_mut().ok_or(MutationError::Unavailable)?;
        if active.persistent_state.language_override(key) != language {
            let previous = active.persistent_state.set_language(key, language);
            if let Err(error) = active.state_store.save(&active.persistent_state) {
                active.persistent_state.restore_language(key, previous);
                tracing::warn!(
                    "{}: {error}",
                    diagnostic(active.fallback_language, "state.save_failed", &[])
                );
                return Err(MutationError::SaveFailed);
            }
            active.needs_recovery_flush = false;
        }
        Ok(())
    }

    pub(crate) const fn active(&self) -> Option<&ActiveRuntime> {
        self.active.as_ref()
    }

    pub(crate) const fn active_mut(&mut self) -> Option<&mut ActiveRuntime> {
        self.active.as_mut()
    }

    #[cfg(test)]
    pub(crate) fn needs_recovery_flush(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.needs_recovery_flush)
    }
}

pub fn new_shared_runtime() -> SharedRuntime {
    Arc::new(Mutex::new(RuntimeSlot::empty()))
}

pub fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn lock(runtime: &SharedRuntime) -> MutexGuard<'_, RuntimeSlot> {
    lock_unpoisoned(runtime)
}

pub fn player_key(player: &Player) -> PlayerKey {
    let id = player.get_id();
    PlayerKey {
        high: id.high,
        low: id.low,
    }
}

pub fn player_entity_id(player: &Player) -> u32 {
    player.as_entity().get_id()
}

pub(crate) const fn player_uuid(key: PlayerKey) -> Uuid {
    Uuid {
        high: key.high,
        low: key.low,
    }
}

pub async fn handle_player_leave(runtime: &SharedRuntime, player: Player) {
    let key = player_key(&player);
    let entity_id = player_entity_id(&player);
    info::cancel_if_entity_matches(runtime, key, entity_id);
    bossbar::remove_bar_if_entity_matches(runtime, key, player, entity_id).await;
}

pub async fn shutdown(runtime: &SharedRuntime) -> (bool, Language, Result<(), String>) {
    let Some(mut active) = lock(runtime).active.take() else {
        return (false, Language::En, Ok(()));
    };

    let fallback_language = active.fallback_language;
    let save_result = if active.needs_recovery_flush {
        active.state_store.save(&active.persistent_state)
    } else {
        Ok(())
    };
    let (bars, reattach_tasks) = active.bossbars.drain_for_shutdown();
    let info_tasks = active.info.drain_pending_tasks();

    for task_id in reattach_tasks.into_iter().chain(info_tasks) {
        scheduler::cancel_task(task_id);
    }
    for bar in bars.into_values() {
        bar.remove_all().await;
    }

    (true, fallback_language, save_result)
}

#[cfg(test)]
fn poll_ready<F: std::future::Future>(future: F) -> Result<F::Output, &'static str> {
    use std::{
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(value) => Ok(value),
        Poll::Pending => Err("test future unexpectedly yielded Pending"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{MutationError, lock, new_shared_runtime, poll_ready, shutdown};
    use crate::{
        config::{BarMetric, Config},
        i18n::Language,
        state::{PersistentState, PlayerKey, StateStore},
        storage::temporary_directory,
    };

    #[test]
    fn shutdown_does_not_write_state_when_uninitialized() -> Result<(), String> {
        let runtime = new_shared_runtime();
        assert!(!lock(&runtime).is_ready());
        let (was_running, fallback, result) =
            poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert!(!was_running);
        assert_eq!(fallback, Language::En);
        assert_eq!(result, Ok(()));
        Ok(())
    }

    #[test]
    fn shutdown_skips_disk_write_when_clean() -> Result<(), String> {
        let directory = temporary_directory("clean");
        let store = StateStore::new(&directory);
        let runtime = new_shared_runtime();
        lock(&runtime).activate(Config::default(), PersistentState::default(), store, false);
        assert!(!lock(&runtime).needs_recovery_flush());

        let (was_running, _, result) = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert!(was_running);
        assert_eq!(result, Ok(()));
        assert!(!directory.join("state.json").exists());

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn shutdown_flushes_recovered_state() -> Result<(), String> {
        let directory = temporary_directory("recovery-flush");
        let store = StateStore::new(&directory);
        let mut persistent_state = PersistentState::default();
        persistent_state.toggle(PlayerKey { high: 7, low: 9 });

        let runtime = new_shared_runtime();
        lock(&runtime).activate(
            Config::default(),
            persistent_state.clone(),
            store.clone(),
            true,
        );
        assert!(lock(&runtime).needs_recovery_flush());

        let (was_running, _, result) = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert!(was_running);
        assert_eq!(result, Ok(()));
        assert!(!lock(&runtime).is_ready());
        assert_eq!(store.load()?.state, persistent_state);

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn encapsulated_mutations_persist_and_skip_noops() -> Result<(), String> {
        let directory = temporary_directory("mutations");
        let store = StateStore::new(&directory);
        let player = PlayerKey { high: 2, low: 3 };
        let runtime = new_shared_runtime();

        assert_eq!(
            lock(&runtime).toggle_player(player),
            Err(MutationError::Unavailable)
        );

        lock(&runtime).activate(
            Config::default(),
            PersistentState::default(),
            store.clone(),
            false,
        );

        assert_eq!(lock(&runtime).set_player_language(player, None), Ok(()));
        assert!(!directory.join("state.json").exists());

        assert_eq!(
            lock(&runtime).set_player_language(player, Some(Language::Ja)),
            Ok(())
        );
        assert_eq!(
            lock(&runtime).resolve_player_language(player, "zh_cn"),
            Language::Ja
        );

        assert_eq!(
            lock(&runtime).set_player_metric(player, BarMetric::Tps),
            Ok(false)
        );
        assert_eq!(lock(&runtime).toggle_player(player), Ok(true));
        assert_eq!(
            lock(&runtime).set_player_metric(player, BarMetric::Ping),
            Ok(true)
        );

        let persisted = store.load()?.state;
        assert!(persisted.is_enabled(player));
        assert_eq!(persisted.metric_override(player), Some(BarMetric::Ping));
        assert_eq!(persisted.language_override(player), Some(Language::Ja));

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn mutation_save_failure_rolls_back_all_preferences_and_preserves_recovery_flag()
    -> Result<(), String> {
        let directory = temporary_directory("rollback");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        fs::write(directory.join("state.json"), "corrupt state")
            .map_err(|error| error.to_string())?;

        let store = StateStore::new(&directory);
        let player = PlayerKey { high: 9, low: 10 };
        let runtime = new_shared_runtime();
        lock(&runtime).activate(Config::default(), PersistentState::default(), store, true);

        assert_eq!(
            lock(&runtime).toggle_player(player),
            Err(MutationError::SaveFailed)
        );
        assert_eq!(
            lock(&runtime).set_player_metric(player, BarMetric::Tps),
            Err(MutationError::SaveFailed)
        );
        assert_eq!(
            lock(&runtime).set_player_language(player, Some(Language::Ja)),
            Err(MutationError::SaveFailed)
        );

        let slot = lock(&runtime);
        assert!(slot.needs_recovery_flush());
        assert_eq!(slot.player_language_override(player), None);
        let active = slot.active().ok_or("expected active runtime")?;
        assert!(!active.persistent_state.is_enabled(player));
        assert_eq!(active.persistent_state.metric_override(player), None);
        drop(slot);

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }
}
