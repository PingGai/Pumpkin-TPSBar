use std::{
    collections::{HashMap, HashSet},
    mem,
    sync::{Arc, Mutex, MutexGuard},
};

use pumpkin_plugin_api::{
    Server,
    boss_bar::{BossBar, BossBarColor, BossBarDivision},
    player::Player,
    scheduler,
    text::TextComponent,
    uuid::Uuid,
};

use crate::{
    config::Config,
    display::{DisplaySnapshot, TitleRenderKey},
    i18n::Localizer,
    state::{PersistentState, PlayerKey, StateStore},
};

pub const PERMISSION_NODE: &str = "tpsbar:command.toggle";
pub const MISSING_BAR_GRACE_TICKS: u8 = 3;

pub type SharedRuntime = Arc<Mutex<RuntimeState>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    Uninitialized,
    Running,
    ShuttingDown,
}

pub struct RuntimeState {
    pub config: Config,
    pub localizer: Localizer,
    pub persistent_state: PersistentState,
    pub state_store: StateStore,
    lifecycle: Lifecycle,
    state_dirty: bool,
    refresh_in_progress: bool,
    next_bar_id: u64,
    next_reattach_gen: u64,
    bars: HashMap<PlayerKey, PlayerBar>,
    in_flight: HashSet<PlayerKey>,
    pending: HashMap<PlayerKey, PlayerOp<Player>>,
    pending_recreate: HashSet<PlayerKey>,
    reattach_tasks: HashMap<PlayerKey, ReattachTask>,
}

struct ReattachTask {
    task_id: u32,
    generation: u64,
    entity_id: u32,
}

struct PlayerBar<B = Arc<BossBar>> {
    id: u64,
    entity_id: u32,
    bossbar: B,
    title_key: TitleRenderKey,
    progress_bits: u32,
    color: BossBarColor,
    missed_ticks: u8,
}

struct SyncRequest<P> {
    player: P,
    entity_id: u32,
    remove_handle: Option<P>,
    raw_tps: f64,
    mspt: f64,
    permission_verified: bool,
    force_recreate: bool,
}

enum PlayerOp<P> {
    Sync(SyncRequest<P>),
    Remove {
        player: Option<P>,
        expected_entity_id: Option<u32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BarUpdateDiff {
    title_changed: bool,
    progress_changed: bool,
    color_changed: bool,
}

impl BarUpdateDiff {
    fn compute(
        current_title: TitleRenderKey,
        current_progress_bits: u32,
        current_color: BossBarColor,
        next_title: TitleRenderKey,
        next_progress_bits: u32,
        next_color: BossBarColor,
    ) -> Self {
        Self {
            title_changed: current_title != next_title,
            progress_changed: current_progress_bits != next_progress_bits,
            color_changed: !colors_equal(current_color, next_color),
        }
    }

    const fn is_noop(self) -> bool {
        !self.title_changed && !self.progress_changed && !self.color_changed
    }
}

const fn colors_equal(left: BossBarColor, right: BossBarColor) -> bool {
    matches!(
        (left, right),
        (BossBarColor::Pink, BossBarColor::Pink)
            | (BossBarColor::Blue, BossBarColor::Blue)
            | (BossBarColor::Red, BossBarColor::Red)
            | (BossBarColor::Green, BossBarColor::Green)
            | (BossBarColor::Yellow, BossBarColor::Yellow)
            | (BossBarColor::Purple, BossBarColor::Purple)
            | (BossBarColor::White, BossBarColor::White)
    )
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            config: Config::default(),
            localizer: Localizer::default(),
            persistent_state: PersistentState::default(),
            state_store: StateStore::new(std::path::Path::new("data")),
            lifecycle: Lifecycle::Uninitialized,
            state_dirty: false,
            refresh_in_progress: false,
            next_bar_id: 1,
            next_reattach_gen: 1,
            bars: HashMap::new(),
            in_flight: HashSet::new(),
            pending: HashMap::new(),
            pending_recreate: HashSet::new(),
            reattach_tasks: HashMap::new(),
        }
    }
}

impl RuntimeState {
    pub fn initialized(
        config: Config,
        localizer: Localizer,
        persistent_state: PersistentState,
        state_store: StateStore,
        state_dirty: bool,
    ) -> Self {
        Self {
            config,
            localizer,
            persistent_state,
            state_store,
            lifecycle: Lifecycle::Running,
            state_dirty,
            refresh_in_progress: false,
            next_bar_id: 1,
            next_reattach_gen: 1,
            bars: HashMap::new(),
            in_flight: HashSet::new(),
            pending: HashMap::new(),
            pending_recreate: HashSet::new(),
            reattach_tasks: HashMap::new(),
        }
    }

    pub const fn is_initialized(&self) -> bool {
        matches!(self.lifecycle, Lifecycle::Running)
    }

    pub const fn is_ready(&self) -> bool {
        matches!(self.lifecycle, Lifecycle::Running)
    }

    pub const fn mark_state_clean(&mut self) {
        self.state_dirty = false;
    }

    fn has_fallback_recreate(&self, key: PlayerKey) -> bool {
        self.pending_recreate.contains(&key) && !self.reattach_tasks.contains_key(&key)
    }

    fn should_consume_pending_recreate(&self, key: PlayerKey, force_recreate: bool) -> bool {
        force_recreate || self.has_fallback_recreate(key)
    }

    #[cfg(test)]
    pub const fn is_state_dirty(&self) -> bool {
        self.state_dirty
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

pub fn player_entity_id(player: &Player) -> u32 {
    player.as_entity().get_id()
}

const fn player_uuid(key: PlayerKey) -> Uuid {
    Uuid {
        high: key.high,
        low: key.low,
    }
}

struct RefreshGuard {
    runtime: SharedRuntime,
}

impl RefreshGuard {
    fn try_acquire(runtime: &SharedRuntime) -> Option<Self> {
        let mut state = lock(runtime);
        if !state.is_ready() || state.refresh_in_progress {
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

struct PlayerSyncGuard {
    runtime: SharedRuntime,
    key: PlayerKey,
    active: bool,
}

impl PlayerSyncGuard {
    fn release(mut self, state: &mut RuntimeState) {
        state.in_flight.remove(&self.key);
        self.active = false;
    }
}

impl Drop for PlayerSyncGuard {
    fn drop(&mut self) {
        if self.active {
            lock(&self.runtime).in_flight.remove(&self.key);
        }
    }
}

fn coalesce_player_op<P>(existing: PlayerOp<P>, incoming: PlayerOp<P>) -> PlayerOp<P> {
    match (existing, incoming) {
        (PlayerOp::Sync(old), PlayerOp::Sync(mut new)) => {
            new.force_recreate = old.force_recreate || new.force_recreate;
            if new.remove_handle.is_none() {
                new.remove_handle = old.remove_handle;
            }
            PlayerOp::Sync(new)
        }
        (
            PlayerOp::Remove {
                expected_entity_id, ..
            },
            PlayerOp::Sync(mut new),
        ) => {
            if expected_entity_id.is_none() {
                new.force_recreate = true;
            }
            PlayerOp::Sync(new)
        }
        (
            PlayerOp::Sync(old),
            PlayerOp::Remove {
                player,
                expected_entity_id,
            },
        ) => {
            if expected_entity_id.is_some_and(|leaving| leaving != old.entity_id) {
                PlayerOp::Sync(old)
            } else {
                PlayerOp::Remove {
                    player: player.or(Some(old.player)),
                    expected_entity_id,
                }
            }
        }
        (
            PlayerOp::Remove {
                player: old_player,
                expected_entity_id: old_eid,
            },
            PlayerOp::Remove {
                player: new_player,
                expected_entity_id: new_eid,
            },
        ) => {
            let expected_entity_id = match (old_eid, new_eid) {
                (None, _) | (_, None) => None,
                (Some(_), Some(id)) => Some(id),
            };
            PlayerOp::Remove {
                player: new_player.or(old_player),
                expected_entity_id,
            }
        }
    }
}

fn collect_evictions<B>(
    bars: &mut HashMap<PlayerKey, PlayerBar<B>>,
    seen_players: &HashSet<PlayerKey>,
    in_flight: &HashSet<PlayerKey>,
) -> Vec<(PlayerKey, u32)> {
    let mut evictions = Vec::new();
    for (&key, bar) in bars.iter_mut() {
        if seen_players.contains(&key) {
            bar.missed_ticks = 0;
            continue;
        }
        if in_flight.contains(&key) {
            continue;
        }
        bar.missed_ticks = bar.missed_ticks.saturating_add(1);
        if bar.missed_ticks >= MISSING_BAR_GRACE_TICKS {
            evictions.push((key, bar.entity_id));
        }
    }
    evictions
}

fn remove_matching_bar<B>(
    bars: &mut HashMap<PlayerKey, PlayerBar<B>>,
    key: PlayerKey,
    expected_entity_id: Option<u32>,
) -> Option<PlayerBar<B>> {
    let matches = bars
        .get(&key)
        .is_some_and(|bar| expected_entity_id.is_none_or(|eid| bar.entity_id == eid));
    if matches { bars.remove(&key) } else { None }
}

pub async fn refresh_all(server: &Server, runtime: &SharedRuntime) {
    let Some(_guard) = RefreshGuard::try_acquire(runtime) else {
        return;
    };
    let should_poll = {
        let state = lock(runtime);
        state.persistent_state.has_enabled_players() || !state.bars.is_empty()
    };
    if !should_poll {
        return;
    }

    let raw_tps = server.get_tps();
    let mspt = server.get_mspt();
    let mut seen_players = HashSet::new();

    for player in server.get_all_players() {
        let key = player_key(&player);
        seen_players.insert(key);
        let (needs_sync, needs_recreate) = {
            let mut state = lock(runtime);
            if !state.is_ready() {
                return;
            }
            if let Some(bar) = state.bars.get_mut(&key) {
                bar.missed_ticks = 0;
            }
            let needs_sync =
                state.persistent_state.is_enabled(key) || state.bars.contains_key(&key);
            let needs_recreate = state.has_fallback_recreate(key);
            (needs_sync, needs_recreate)
        };
        if !needs_sync {
            continue;
        }
        let entity_id = player_entity_id(&player);
        let remove_handle = if needs_recreate {
            server.get_player_by_uuid(player_uuid(key))
        } else {
            None
        };
        dispatch_player_op(
            runtime,
            key,
            PlayerOp::Sync(SyncRequest {
                player,
                entity_id,
                remove_handle,
                raw_tps,
                mspt,
                permission_verified: false,
                force_recreate: false,
            }),
        )
        .await;
    }

    let evictions = {
        let mut state = lock(runtime);
        if !state.is_ready() {
            return;
        }
        let state = &mut *state;
        collect_evictions(&mut state.bars, &seen_players, &state.in_flight)
    };
    for (key, expected_entity_id) in evictions {
        dispatch_player_op(
            runtime,
            key,
            PlayerOp::Remove {
                player: None,
                expected_entity_id: Some(expected_entity_id),
            },
        )
        .await;
    }
}

pub async fn refresh_player_verified(server: &Server, player: Player, runtime: &SharedRuntime) {
    refresh_player_inner(server, player, runtime, true, false).await;
}

pub async fn join_player(server: &Server, player: Player, runtime: &SharedRuntime) {
    refresh_player_inner(server, player, runtime, false, true).await;
}

async fn refresh_player_inner(
    server: &Server,
    player: Player,
    runtime: &SharedRuntime,
    permission_verified: bool,
    force_recreate: bool,
) {
    let key = player_key(&player);
    let should_sample = {
        let state = lock(runtime);
        state.is_ready()
            && (state.persistent_state.is_enabled(key) || state.bars.contains_key(&key))
    };
    if !should_sample {
        return;
    }
    let entity_id = player_entity_id(&player);
    let remove_handle = if force_recreate {
        server.get_player_by_uuid(player_uuid(key))
    } else {
        None
    };
    let raw_tps = server.get_tps();
    let mspt = server.get_mspt();
    dispatch_player_op(
        runtime,
        key,
        PlayerOp::Sync(SyncRequest {
            player,
            entity_id,
            remove_handle,
            raw_tps,
            mspt,
            permission_verified,
            force_recreate,
        }),
    )
    .await;
}

pub async fn remove_bar_for_player(runtime: &SharedRuntime, key: PlayerKey, player: Player) {
    dispatch_player_op(
        runtime,
        key,
        PlayerOp::Remove {
            player: Some(player),
            expected_entity_id: None,
        },
    )
    .await;
}

pub async fn remove_bar_if_entity_matches(
    runtime: &SharedRuntime,
    key: PlayerKey,
    player: Player,
    leaving_entity_id: u32,
) {
    dispatch_player_op(
        runtime,
        key,
        PlayerOp::Remove {
            player: Some(player),
            expected_entity_id: Some(leaving_entity_id),
        },
    )
    .await;
}

pub fn schedule_reattach(runtime: &SharedRuntime, key: PlayerKey, entity_id: u32) {
    let (generation, previous_task) = {
        let mut state = lock(runtime);
        if !state.is_ready() || !state.persistent_state.is_enabled(key) {
            return;
        }
        state.pending_recreate.insert(key);
        let generation = state.next_reattach_gen;
        state.next_reattach_gen = state.next_reattach_gen.wrapping_add(1);
        let previous_task = state.reattach_tasks.remove(&key).map(|task| task.task_id);
        (generation, previous_task)
    };
    if let Some(previous_task) = previous_task {
        scheduler::cancel_task(previous_task);
    }

    let task_runtime = Arc::clone(runtime);
    let task_id = scheduler::schedule_delayed_task(1, move |server| async move {
        let should_run = {
            let mut state = lock(&task_runtime);
            let matching_gen = state
                .reattach_tasks
                .get(&key)
                .is_some_and(|task| task.generation == generation);
            if matching_gen {
                state.reattach_tasks.remove(&key);
            }
            matching_gen && state.is_ready() && state.persistent_state.is_enabled(key)
        };
        if !should_run {
            return;
        }
        let Some(player) = server.get_player_by_uuid(player_uuid(key)) else {
            return;
        };
        let remove_handle = server.get_player_by_uuid(player_uuid(key));
        let entity_id = player_entity_id(&player);
        let raw_tps = server.get_tps();
        let mspt = server.get_mspt();
        dispatch_player_op(
            &task_runtime,
            key,
            PlayerOp::Sync(SyncRequest {
                player,
                entity_id,
                remove_handle,
                raw_tps,
                mspt,
                permission_verified: false,
                force_recreate: true,
            }),
        )
        .await;
    });

    let cancel_immediately = {
        let mut state = lock(runtime);
        let superseded = state
            .reattach_tasks
            .get(&key)
            .is_some_and(|existing| existing.generation != generation);
        if !state.is_ready() || !state.persistent_state.is_enabled(key) || superseded {
            true
        } else {
            state.reattach_tasks.insert(
                key,
                ReattachTask {
                    task_id,
                    generation,
                    entity_id,
                },
            );
            false
        }
    };
    if cancel_immediately {
        scheduler::cancel_task(task_id);
    }
}

async fn dispatch_player_op(runtime: &SharedRuntime, key: PlayerKey, op: PlayerOp<Player>) {
    let guard = {
        let mut state = lock(runtime);
        if !state.is_ready() {
            return;
        }
        if state.in_flight.contains(&key) {
            let merged = match state.pending.remove(&key) {
                Some(existing) => coalesce_player_op(existing, op),
                None => op,
            };
            state.pending.insert(key, merged);
            return;
        }
        state.in_flight.insert(key);
        PlayerSyncGuard {
            runtime: Arc::clone(runtime),
            key,
            active: true,
        }
    };

    let mut current_op = op;
    loop {
        execute_player_op(key, current_op, runtime).await;
        let next_op = {
            let mut state = lock(runtime);
            if !state.is_ready() {
                state.pending.remove(&key);
                guard.release(&mut state);
                return;
            }
            if let Some(pending) = state.pending.remove(&key) {
                pending
            } else {
                guard.release(&mut state);
                return;
            }
        };
        current_op = next_op;
    }
}

enum PlannedBarAction {
    RemoveAndStop {
        old_bar: Option<PlayerBar>,
        cancel_task: Option<u32>,
    },
    Noop,
    Update {
        bar_id: u64,
        bossbar: Arc<BossBar>,
        new_title: Option<TextComponent>,
        new_progress: Option<f32>,
        new_color: Option<BossBarColor>,
        target_title_key: TitleRenderKey,
        target_progress_bits: u32,
        target_color: BossBarColor,
    },
    Create {
        old_bar: Option<PlayerBar>,
        bar_id: u64,
        bossbar: Arc<BossBar>,
        progress: f32,
        title_key: TitleRenderKey,
        progress_bits: u32,
        color: BossBarColor,
    },
}

async fn execute_player_op(key: PlayerKey, op: PlayerOp<Player>, runtime: &SharedRuntime) {
    match op {
        PlayerOp::Remove {
            player,
            expected_entity_id,
        } => {
            let (removed_bar, cancel_task) = {
                let mut state = lock(runtime);
                let removed_bar = remove_matching_bar(&mut state.bars, key, expected_entity_id);
                let should_clear_reattach = match expected_entity_id {
                    None => true,
                    Some(leaving_eid) => state
                        .bars
                        .get(&key)
                        .is_none_or(|bar| bar.entity_id == leaving_eid),
                };
                let cancel_task = if should_clear_reattach {
                    let cancel_reattach = state.reattach_tasks.get(&key).is_some_and(|task| {
                        expected_entity_id.is_none_or(|eid| task.entity_id == eid)
                    });
                    if cancel_reattach {
                        state.pending_recreate.remove(&key);
                        state.reattach_tasks.remove(&key).map(|task| task.task_id)
                    } else {
                        if expected_entity_id.is_none() {
                            state.pending_recreate.remove(&key);
                        }
                        None
                    }
                } else {
                    None
                };
                (removed_bar, cancel_task)
            };
            if let Some(task_id) = cancel_task {
                scheduler::cancel_task(task_id);
            }
            if let Some(bar) = removed_bar {
                remove_bossbar(&bar.bossbar, player).await;
            }
        }
        PlayerOp::Sync(req) => {
            execute_sync_request(key, req, runtime).await;
        }
    }
}

async fn execute_sync_request(key: PlayerKey, req: SyncRequest<Player>, runtime: &SharedRuntime) {
    let (should_show, config) = {
        let state = lock(runtime);
        (
            state.is_ready() && state.persistent_state.is_enabled(key),
            state.config.clone(),
        )
    };
    if !should_show
        || (!req.permission_verified
            && !req.player.has_permission(PERMISSION_NODE.to_string()).await)
    {
        clear_bar_and_reattach(key, Some(req.player), runtime).await;
        return;
    }

    let locale = req.player.get_locale();
    let ping = req.player.get_ping();
    let planned = {
        let mut state = lock(runtime);
        plan_bar_action(&mut state, key, &req, &config, &locale, ping)
    };
    apply_planned_bar_action(key, req, planned, runtime).await;
}

async fn clear_bar_and_reattach(key: PlayerKey, player: Option<Player>, runtime: &SharedRuntime) {
    let (old_bar, cancel_task) = {
        let mut state = lock(runtime);
        state.pending_recreate.remove(&key);
        let cancel_task = state.reattach_tasks.remove(&key).map(|task| task.task_id);
        (state.bars.remove(&key), cancel_task)
    };
    if let Some(task_id) = cancel_task {
        scheduler::cancel_task(task_id);
    }
    if let Some(bar) = old_bar {
        remove_bossbar(&bar.bossbar, player).await;
    }
}

fn plan_bar_action(
    state: &mut RuntimeState,
    key: PlayerKey,
    req: &SyncRequest<Player>,
    config: &Config,
    locale: &str,
    ping: u32,
) -> PlannedBarAction {
    if !state.is_ready() || !state.persistent_state.is_enabled(key) {
        state.pending_recreate.remove(&key);
        let cancel_task = state.reattach_tasks.remove(&key).map(|task| task.task_id);
        return PlannedBarAction::RemoveAndStop {
            old_bar: state.bars.remove(&key),
            cancel_task,
        };
    }

    let metric = state.persistent_state.metric(key, config.bar.metric);
    let snapshot = DisplaySnapshot::new(req.raw_tps, req.mspt, ping, config, metric);
    let title_key = snapshot.title_key(locale, &config.fallback_locale);
    let progress = snapshot.progress;
    let progress_bits = progress.to_bits();
    let color = snapshot.bossbar_color();
    let consume_pending_recreate = state.should_consume_pending_recreate(key, req.force_recreate);
    let needs_recreate = consume_pending_recreate
        || state
            .bars
            .get(&key)
            .is_some_and(|bar| bar.entity_id != req.entity_id);
    let localizer = state.localizer;

    if !needs_recreate && let Some(entry) = state.bars.get_mut(&key) {
        entry.missed_ticks = 0;
        let diff = BarUpdateDiff::compute(
            entry.title_key,
            entry.progress_bits,
            entry.color,
            title_key,
            progress_bits,
            color,
        );
        if diff.is_noop() {
            return PlannedBarAction::Noop;
        }
        let new_title = diff
            .title_changed
            .then(|| snapshot.title(localizer, locale, &config.fallback_locale));
        let new_progress = diff.progress_changed.then_some(progress);
        let new_color = diff.color_changed.then_some(color);
        return PlannedBarAction::Update {
            bar_id: entry.id,
            bossbar: Arc::clone(&entry.bossbar),
            new_title,
            new_progress,
            new_color,
            target_title_key: title_key,
            target_progress_bits: progress_bits,
            target_color: color,
        };
    }

    let old_bar = state.bars.remove(&key);
    if consume_pending_recreate {
        state.pending_recreate.remove(&key);
    }
    let title = snapshot.title(localizer, locale, &config.fallback_locale);
    let bar_id = state.next_bar_id;
    state.next_bar_id = state.next_bar_id.wrapping_add(1);
    let bossbar = Arc::new(BossBar::new(title, color, BossBarDivision::NoDivision));
    PlannedBarAction::Create {
        old_bar,
        bar_id,
        bossbar,
        progress,
        title_key,
        progress_bits,
        color,
    }
}

async fn apply_planned_bar_action(
    key: PlayerKey,
    req: SyncRequest<Player>,
    planned: PlannedBarAction,
    runtime: &SharedRuntime,
) {
    match planned {
        PlannedBarAction::RemoveAndStop {
            old_bar,
            cancel_task,
        } => {
            if let Some(task_id) = cancel_task {
                scheduler::cancel_task(task_id);
            }
            if let Some(bar) = old_bar {
                remove_bossbar(&bar.bossbar, Some(req.player)).await;
            }
        }
        PlannedBarAction::Noop => {}
        PlannedBarAction::Update {
            bar_id,
            bossbar,
            new_title,
            new_progress,
            new_color,
            target_title_key,
            target_progress_bits,
            target_color,
        } => {
            if let Some(title) = new_title {
                bossbar.set_title(title).await;
            }
            if let Some(progress) = new_progress {
                bossbar.set_health(progress).await;
            }
            if let Some(color) = new_color {
                bossbar.set_color(color).await;
            }
            let mut state = lock(runtime);
            if let Some(entry) = state.bars.get_mut(&key)
                && entry.id == bar_id
            {
                entry.title_key = target_title_key;
                entry.progress_bits = target_progress_bits;
                entry.color = target_color;
                entry.missed_ticks = 0;
            }
        }
        PlannedBarAction::Create {
            old_bar,
            bar_id,
            bossbar,
            progress,
            title_key,
            progress_bits,
            color,
        } => {
            if let Some(old_bar) = old_bar {
                remove_bossbar(&old_bar.bossbar, req.remove_handle).await;
            }
            bossbar.set_health(progress).await;
            bossbar.add_player(req.player).await;

            let cleanup_player = {
                let mut state = lock(runtime);
                if state.is_ready() && state.persistent_state.is_enabled(key) {
                    state.bars.insert(
                        key,
                        PlayerBar {
                            id: bar_id,
                            entity_id: req.entity_id,
                            bossbar: Arc::clone(&bossbar),
                            title_key,
                            progress_bits,
                            color,
                            missed_ticks: 0,
                        },
                    );
                    None
                } else {
                    let handle = match state.pending.get_mut(&key) {
                        Some(PlayerOp::Remove { player, .. }) => player.take(),
                        _ => None,
                    };
                    Some(handle)
                }
            };
            if let Some(handle) = cleanup_player {
                remove_bossbar(&bossbar, handle).await;
            }
        }
    }
}

async fn remove_bossbar(bossbar: &BossBar, player: Option<Player>) {
    if let Some(player) = player {
        bossbar.remove_player(player).await;
    }
    bossbar.remove_all().await;
}

pub async fn shutdown(runtime: &SharedRuntime) -> Result<(), String> {
    let (save_result, bars, reattach_tasks) = {
        let mut state = lock(runtime);
        let was_running = matches!(state.lifecycle, Lifecycle::Running);
        state.lifecycle = Lifecycle::ShuttingDown;
        state.pending.clear();
        state.pending_recreate.clear();
        let reattach_tasks = mem::take(&mut state.reattach_tasks);
        let save_result = if was_running && state.state_dirty {
            let result = state.state_store.save(&state.persistent_state);
            if result.is_ok() {
                state.state_dirty = false;
            }
            result
        } else {
            Ok(())
        };
        let bars = mem::take(&mut state.bars);
        (save_result, bars, reattach_tasks)
    };
    for task in reattach_tasks.into_values() {
        scheduler::cancel_task(task.task_id);
    }
    for bar in bars.into_values() {
        bar.bossbar.remove_all().await;
    }
    save_result
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, HashSet},
        fs,
        future::Future,
        path::PathBuf,
        pin::pin,
        process,
        task::{Context, Poll, Waker},
        time::SystemTime,
    };

    use pumpkin_plugin_api::boss_bar::BossBarColor;

    use super::{
        BarUpdateDiff, MISSING_BAR_GRACE_TICKS, PlayerBar, PlayerOp, ReattachTask, RefreshGuard,
        RuntimeState, SyncRequest, coalesce_player_op, collect_evictions, lock, new_shared_runtime,
        remove_matching_bar, shutdown,
    };
    use crate::{
        config::{BarMetric, Config},
        display::DisplaySnapshot,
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

    fn sample_bar(id: u64, entity_id: u32) -> PlayerBar<()> {
        let config = Config::default();
        let snapshot = DisplaySnapshot::new(20.0, 20.0, 10, &config, BarMetric::Mspt);
        PlayerBar {
            id,
            entity_id,
            bossbar: (),
            title_key: snapshot.title_key("zh_cn", "zh_cn"),
            progress_bits: snapshot.progress.to_bits(),
            color: snapshot.bossbar_color(),
            missed_ticks: 0,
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
        assert!(!lock(&runtime).is_ready());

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
    fn shutdown_skips_disk_write_when_clean() -> Result<(), String> {
        let directory = temporary_directory("clean");
        let store = StateStore::new(&directory);
        let runtime = new_shared_runtime();
        *lock(&runtime) = RuntimeState::initialized(
            Config::default(),
            Localizer::load()?,
            PersistentState::default(),
            store,
            false,
        );
        assert!(!lock(&runtime).is_state_dirty());

        let result = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert_eq!(result, Ok(()));
        assert!(!directory.join("state.json").exists());

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn shutdown_saves_state_when_dirty_or_recovered() -> Result<(), String> {
        let directory = temporary_directory("dirty");
        let store = StateStore::new(&directory);
        let mut persistent_state = PersistentState::default();
        persistent_state.toggle(PlayerKey { high: 7, low: 9 });

        let runtime = new_shared_runtime();
        *lock(&runtime) = RuntimeState::initialized(
            Config::default(),
            Localizer::load()?,
            persistent_state.clone(),
            store.clone(),
            true,
        );
        assert!(lock(&runtime).is_state_dirty());

        let result = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        assert_eq!(result, Ok(()));
        assert!(!lock(&runtime).is_state_dirty());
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
            false,
        );

        let guard = RefreshGuard::try_acquire(&runtime);
        assert!(guard.is_some());
        assert!(RefreshGuard::try_acquire(&runtime).is_none());
        drop(guard);
        assert!(RefreshGuard::try_acquire(&runtime).is_some());

        poll_ready(shutdown(&runtime)).map_err(str::to_string)??;
        assert!(!lock(&runtime).is_ready());
        assert!(RefreshGuard::try_acquire(&runtime).is_none());

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    #[test]
    fn missing_bar_grace_window_resets_when_seen_and_evicts_after_threshold() {
        let key = PlayerKey { high: 1, low: 2 };
        let mut bars = HashMap::from([(key, sample_bar(1, 42))]);
        let empty = HashSet::new();
        let seen = HashSet::from([key]);

        assert_eq!(collect_evictions(&mut bars, &empty, &empty), Vec::new());
        assert_eq!(bars[&key].missed_ticks, 1);
        assert_eq!(collect_evictions(&mut bars, &empty, &empty), Vec::new());
        assert_eq!(bars[&key].missed_ticks, 2);

        // Seen online resets consecutive misses.
        assert_eq!(collect_evictions(&mut bars, &seen, &empty), Vec::new());
        assert_eq!(bars[&key].missed_ticks, 0);

        // In-flight players are never counted as missing.
        assert_eq!(collect_evictions(&mut bars, &empty, &seen), Vec::new());
        assert_eq!(bars[&key].missed_ticks, 0);

        // Consecutive misses reaching MISSING_BAR_GRACE_TICKS evict the bar.
        for expected_miss in 1..MISSING_BAR_GRACE_TICKS {
            assert_eq!(collect_evictions(&mut bars, &empty, &empty), Vec::new());
            assert_eq!(bars[&key].missed_ticks, expected_miss);
        }
        assert_eq!(
            collect_evictions(&mut bars, &empty, &empty),
            vec![(key, 42)]
        );
    }

    #[test]
    fn leave_removal_only_removes_matching_entity_session() {
        let key = PlayerKey { high: 3, low: 4 };
        let mut bars = HashMap::from([(key, sample_bar(1, 200))]);

        // Delayed leave from old session (entity 100) must not delete new session's bar (entity 200).
        assert!(remove_matching_bar(&mut bars, key, Some(100)).is_none());
        assert!(bars.contains_key(&key));

        // Matching entity removes the bar.
        assert!(remove_matching_bar(&mut bars, key, Some(200)).is_some());
        assert!(!bars.contains_key(&key));
    }

    #[test]
    fn coalesce_preserves_force_recreate_and_ignores_stale_leave() -> Result<(), String> {
        let sync_recreate = PlayerOp::Sync(SyncRequest {
            player: "new-session",
            entity_id: 20,
            remove_handle: Some("old-handle"),
            raw_tps: 20.0,
            mspt: 15.0,
            permission_verified: false,
            force_recreate: true,
        });
        let regular_refresh = PlayerOp::Sync(SyncRequest {
            player: "new-session-2",
            entity_id: 20,
            remove_handle: None,
            raw_tps: 19.5,
            mspt: 22.0,
            permission_verified: false,
            force_recreate: false,
        });

        let merged = coalesce_player_op(sync_recreate, regular_refresh);
        let PlayerOp::Sync(req) = merged else {
            return Err("expected coalesced Sync".to_string());
        };
        assert!(req.force_recreate);
        assert_eq!(req.remove_handle, Some("old-handle"));
        assert_eq!(req.player, "new-session-2");

        // Stale LeaveHandler from entity 10 must not overwrite Sync for entity 20.
        let stale_leave = PlayerOp::Remove {
            player: Some("old-session"),
            expected_entity_id: Some(10),
        };
        let after_stale = coalesce_player_op(PlayerOp::Sync(req), stale_leave);
        assert!(matches!(
            after_stale,
            PlayerOp::Sync(SyncRequest { entity_id: 20, .. })
        ));

        // Unconditional disable overrides queued Sync.
        let disable = PlayerOp::Remove {
            player: Some("disable-handle"),
            expected_entity_id: None,
        };
        let after_disable = coalesce_player_op(after_stale, disable);
        assert!(matches!(
            after_disable,
            PlayerOp::Remove {
                player: Some("disable-handle"),
                expected_entity_id: None
            }
        ));
        Ok(())
    }

    #[test]
    fn bar_update_diff_skips_unchanged_fields() {
        let config = Config::default();
        let a = DisplaySnapshot::new(20.0, 20.0, 10, &config, BarMetric::Tps);
        let b = DisplaySnapshot::new(20.0, 20.001, 10, &config, BarMetric::Tps);
        let diff_noop = BarUpdateDiff::compute(
            a.title_key("en_us", "zh_cn"),
            a.progress.to_bits(),
            a.bossbar_color(),
            b.title_key("en_us", "zh_cn"),
            b.progress.to_bits(),
            b.bossbar_color(),
        );
        assert!(diff_noop.is_noop());

        let c = DisplaySnapshot::new(20.0, 40.0, 10, &config, BarMetric::Tps);
        let diff_color_and_title = BarUpdateDiff::compute(
            a.title_key("en_us", "zh_cn"),
            a.progress.to_bits(),
            a.bossbar_color(),
            c.title_key("en_us", "zh_cn"),
            c.progress.to_bits(),
            c.bossbar_color(),
        );
        assert!(diff_color_and_title.title_changed);
        assert!(!diff_color_and_title.progress_changed);
        assert!(diff_color_and_title.color_changed);
        assert!(matches!(c.bossbar_color(), BossBarColor::Yellow));
    }

    #[test]
    fn pending_recreate_waits_for_delayed_task_and_falls_back_after_miss() -> Result<(), String> {
        let directory = temporary_directory("pending-recreate");
        let key = PlayerKey { high: 11, low: 22 };
        let mut state = RuntimeState::initialized(
            Config::default(),
            Localizer::load()?,
            PersistentState::default(),
            StateStore::new(&directory),
            false,
        );

        // PlayerChangeWorldEvent marks pending_recreate and registers a T+1 delayed task.
        state.pending_recreate.insert(key);
        state.reattach_tasks.insert(
            key,
            ReattachTask {
                task_id: 7,
                generation: 1,
                entity_id: 42,
            },
        );

        // A periodic refresh ticking before CRespawn must NOT consume pending_recreate.
        assert!(!state.has_fallback_recreate(key));
        assert!(!state.should_consume_pending_recreate(key, false));
        assert!(state.pending_recreate.contains(&key));

        // A forced reattach (when the delayed task finds the player) DOES consume pending_recreate.
        assert!(state.should_consume_pending_recreate(key, true));

        // If the T+1 delayed task misses the player during chunk unload, it removes itself from
        // reattach_tasks while leaving pending_recreate set; the next refresh falls back to recreate.
        state.reattach_tasks.remove(&key);
        assert!(state.has_fallback_recreate(key));
        assert!(state.should_consume_pending_recreate(key, false));

        let _ = fs::remove_dir_all(directory);
        Ok(())
    }
}
