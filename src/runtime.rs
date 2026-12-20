use std::{
    collections::{HashMap, HashSet},
    mem,
    sync::{Arc, Mutex, MutexGuard},
};

use pumpkin_plugin_api::{
    Server,
    boss_bar::{BossBar, BossBarColor, BossBarDivision},
    player::Player,
    text::TextComponent,
};

use crate::{
    config::Config,
    display::DisplaySnapshot,
    i18n::Localizer,
    state::{PersistentState, PlayerKey, StateStore},
};

pub const PERMISSION_NODE: &str = "tpsbar:command.toggle";

pub type SharedRuntime = Arc<Mutex<RuntimeState>>;

pub struct RuntimeState {
    pub config: Config,
    pub localizer: Localizer,
    pub persistent_state: PersistentState,
    pub state_store: StateStore,
    initialized: bool,
    shutting_down: bool,
    refresh_in_progress: bool,
    next_bar_id: u64,
    bars: HashMap<PlayerKey, PlayerBar>,
}

struct PlayerBar {
    id: u64,
    bossbar: Arc<BossBar>,
    color: BossBarColor,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            config: Config::default(),
            localizer: Localizer::default(),
            persistent_state: PersistentState::default(),
            state_store: StateStore::new(std::path::Path::new("data")),
            initialized: false,
            shutting_down: false,
            refresh_in_progress: false,
            next_bar_id: 1,
            bars: HashMap::new(),
        }
    }
}

impl RuntimeState {
    pub fn initialized(
        config: Config,
        localizer: Localizer,
        persistent_state: PersistentState,
        state_store: StateStore,
    ) -> Self {
        Self {
            config,
            localizer,
            persistent_state,
            state_store,
            initialized: true,
            shutting_down: false,
            refresh_in_progress: false,
            next_bar_id: 1,
            bars: HashMap::new(),
        }
    }

    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }
}

pub fn new_shared_runtime() -> SharedRuntime {
    Arc::new(Mutex::new(RuntimeState::default()))
}

pub fn lock(runtime: &SharedRuntime) -> MutexGuard<'_, RuntimeState> {
    runtime
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn player_key(player: &Player) -> PlayerKey {
    let id = player.get_id();
    PlayerKey {
        high: id.high,
        low: id.low,
    }
}

struct RefreshGuard {
    runtime: SharedRuntime,
}

impl RefreshGuard {
    fn try_acquire(runtime: &SharedRuntime) -> Option<Self> {
        let mut state = lock(runtime);
        if !state.initialized || state.shutting_down || state.refresh_in_progress {
            return None;
        }
        state.refresh_in_progress = true;
        Some(Self {
            runtime: Arc::clone(runtime),
        })
    }
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        lock(&self.runtime).refresh_in_progress = false;
    }
}

enum BarAction {
    Update {
        bossbar: Arc<BossBar>,
        title: TextComponent,
        progress: f32,
        new_color: Option<BossBarColor>,
    },
    Create {
        bar_id: u64,
        bossbar: Arc<BossBar>,
        progress: f32,
    },
}

pub async fn refresh_all(server: &Server, runtime: &SharedRuntime) {
    let Some(_guard) = RefreshGuard::try_acquire(runtime) else {
        return;
    };
    let (config, candidates, should_poll) = {
        let state = lock(runtime);
        let candidates = state
            .bars
            .iter()
            .map(|(key, bar)| (*key, bar.id))
            .collect::<Vec<_>>();
        let should_poll = state.persistent_state.has_enabled_players() || !candidates.is_empty();
        (state.config.clone(), candidates, should_poll)
    };
    if !should_poll {
        return;
    }

    let raw_tps = server.get_tps();
    let mspt = server.get_mspt();
    let mut active_players = HashSet::new();

    for player in server.get_all_players() {
        if let Some(key) = refresh_player_with_sample(player, runtime, &config, raw_tps, mspt).await
        {
            active_players.insert(key);
        }
    }

    let removed = {
        let mut state = lock(runtime);
        candidates
            .into_iter()
            .filter_map(|(key, id)| {
                if !active_players.contains(&key)
                    && state.bars.get(&key).is_some_and(|bar| bar.id == id)
                {
                    state.bars.remove(&key)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    for bar in removed {
        bar.bossbar.remove_all().await;
    }
}

pub async fn refresh_player(server: &Server, player: Player, runtime: &SharedRuntime) {
    let key = player_key(&player);
    let (config, should_sample) = {
        let state = lock(runtime);
        if !state.initialized || state.shutting_down {
            return;
        }
        let should_sample = state.persistent_state.is_enabled(key) || state.bars.contains_key(&key);
        (state.config.clone(), should_sample)
    };
    if !should_sample {
        return;
    }
    let raw_tps = server.get_tps();
    let mspt = server.get_mspt();
    let _ = refresh_player_with_sample(player, runtime, &config, raw_tps, mspt).await;
}

async fn refresh_player_with_sample(
    player: Player,
    runtime: &SharedRuntime,
    config: &Config,
    raw_tps: f64,
    mspt: f64,
) -> Option<PlayerKey> {
    let key = player_key(&player);
    let is_enabled = {
        let state = lock(runtime);
        state.initialized && !state.shutting_down && state.persistent_state.is_enabled(key)
    };
    if !is_enabled || !player.has_permission(PERMISSION_NODE.to_string()).await {
        remove_bar(runtime, key).await;
        return None;
    }

    let locale = player.get_locale();
    let ping = player.get_ping();
    let action = {
        let mut state = lock(runtime);
        if !state.initialized || state.shutting_down || !state.persistent_state.is_enabled(key) {
            None
        } else {
            let metric = state.persistent_state.metric(key, config.bar.metric);
            let snapshot = DisplaySnapshot::new(raw_tps, mspt, ping, config, metric);
            let title = snapshot.title(&state.localizer, &locale, &config.fallback_locale);
            let color = snapshot.bossbar_color();
            if let Some(entry) = state.bars.get_mut(&key) {
                let new_color = (entry.color != color).then_some(color);
                if new_color.is_some() {
                    entry.color = color;
                }
                Some(BarAction::Update {
                    bossbar: Arc::clone(&entry.bossbar),
                    title,
                    progress: snapshot.progress,
                    new_color,
                })
            } else {
                let bar_id = state.next_bar_id;
                state.next_bar_id = state.next_bar_id.wrapping_add(1);
                let bossbar = Arc::new(BossBar::new(title, color, BossBarDivision::NoDivision));
                state.bars.insert(
                    key,
                    PlayerBar {
                        id: bar_id,
                        bossbar: Arc::clone(&bossbar),
                        color,
                    },
                );
                Some(BarAction::Create {
                    bar_id,
                    bossbar,
                    progress: snapshot.progress,
                })
            }
        }
    };

    let Some(action) = action else {
        remove_bar(runtime, key).await;
        return None;
    };

    match action {
        BarAction::Update {
            bossbar,
            title,
            progress,
            new_color,
        } => {
            bossbar.set_title(title).await;
            bossbar.set_health(progress).await;
            if let Some(color) = new_color {
                bossbar.set_color(color).await;
            }
            Some(key)
        }
        BarAction::Create {
            bar_id,
            bossbar,
            progress,
        } => {
            bossbar.set_health(progress).await;
            bossbar.add_player(player).await;
            let still_active = {
                let state = lock(runtime);
                state.initialized
                    && !state.shutting_down
                    && state.persistent_state.is_enabled(key)
                    && state.bars.get(&key).is_some_and(|bar| bar.id == bar_id)
            };
            if !still_active {
                bossbar.remove_all().await;
                return None;
            }
            Some(key)
        }
    }
}

pub async fn remove_bar(runtime: &SharedRuntime, key: PlayerKey) {
    let removed = lock(runtime).bars.remove(&key);
    if let Some(bar) = removed {
        bar.bossbar.remove_all().await;
    }
}

pub async fn shutdown(runtime: &SharedRuntime) -> Result<(), String> {
    let (save_result, bars) = {
        let mut state = lock(runtime);
        state.shutting_down = true;
        let save_result = if state.initialized {
            state.state_store.save(&state.persistent_state)
        } else {
            Ok(())
        };
        let bars = mem::take(&mut state.bars);
        (save_result, bars)
    };
    for bar in bars.into_values() {
        bar.bossbar.remove_all().await;
    }
    save_result
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        future::Future,
        path::PathBuf,
        pin::pin,
        process,
        task::{Context, Poll, Waker},
        time::SystemTime,
    };

    use super::{RefreshGuard, RuntimeState, lock, new_shared_runtime, shutdown};
    use crate::{
        config::Config,
        i18n::Localizer,
        state::{PersistentState, PlayerKey, StateStore},
    };

    fn temporary_directory(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!("tpsbar-runtime-{tag}-{}-{nanos}", process::id()))
    }

    fn poll_ready<F: Future>(future: F) -> Result<F::Output, &'static str> {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => Ok(value),
            Poll::Pending => Err("test future unexpectedly yielded Pending"),
        }
    }

    #[test]
    fn shutdown_does_not_write_state_when_uninitialized() -> Result<(), String> {
        let directory = temporary_directory("uninit");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let state_path = directory.join("state.json");
        fs::write(&state_path, "damaged").map_err(|error| error.to_string())?;

        let runtime = new_shared_runtime();
        lock(&runtime).state_store = StateStore::new(&directory);
        assert!(!lock(&runtime).is_initialized());

        let result = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert_eq!(result, Ok(()));
        assert_eq!(
            fs::read_to_string(&state_path).map_err(|error| error.to_string())?,
            "damaged"
        );

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn shutdown_saves_state_when_initialized() -> Result<(), String> {
        let directory = temporary_directory("init");
        let store = StateStore::new(&directory);
        let mut persistent_state = PersistentState::default();
        persistent_state.toggle(PlayerKey { high: 7, low: 9 });

        let runtime = new_shared_runtime();
        *lock(&runtime) = RuntimeState::initialized(
            Config::default(),
            Localizer::load()?,
            persistent_state.clone(),
            store.clone(),
        );

        let result = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert_eq!(result, Ok(()));
        assert_eq!(store.load()?.state, persistent_state);

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn refresh_guard_prevents_overlap_and_blocks_during_shutdown() -> Result<(), String> {
        let directory = temporary_directory("guard");
        let runtime = new_shared_runtime();
        assert!(RefreshGuard::try_acquire(&runtime).is_none());

        *lock(&runtime) = RuntimeState::initialized(
            Config::default(),
            Localizer::load()?,
            PersistentState::default(),
            StateStore::new(&directory),
        );

        let guard = RefreshGuard::try_acquire(&runtime);
        assert!(guard.is_some());
        assert!(RefreshGuard::try_acquire(&runtime).is_none());
        drop(guard);
        assert!(RefreshGuard::try_acquire(&runtime).is_some());

        poll_ready(shutdown(&runtime)).map_err(str::to_string)??;
        assert!(RefreshGuard::try_acquire(&runtime).is_none());

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }
}
