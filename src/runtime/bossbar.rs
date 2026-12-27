//! Per-player `BossBar` synchronization, packet deduplication, eviction grace,
//! and delayed reattachment across respawns and dimension changes.

use std::{
    collections::{HashMap, HashSet},
    mem,
    sync::Arc,
};

use pumpkin_plugin_api::{
    Server,
    boss_bar::{BossBar, BossBarDivision},
    player::Player,
    scheduler,
    text::TextComponent,
};

use crate::{
    config::Config,
    display::{BarColor, DisplaySnapshot, TitleRenderKey},
    runtime::{
        ActiveRuntime, PERMISSION_TOGGLE, SharedRuntime, lock, player_entity_id, player_key,
        player_uuid,
    },
    state::PlayerKey,
};

pub const MISSING_BAR_GRACE_TICKS: u8 = 3;

pub(crate) struct BossBarManager {
    refresh_in_progress: bool,
    next_bar_id: u64,
    next_reattach_gen: u64,
    bars: HashMap<PlayerKey, PlayerBar>,
    in_flight: HashSet<PlayerKey>,
    pending: HashMap<PlayerKey, PlayerOp<Player>>,
    pending_recreate: HashSet<PlayerKey>,
    reattach_tasks: HashMap<PlayerKey, ReattachTask>,
}

impl BossBarManager {
    pub(crate) fn new() -> Self {
        Self {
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

    fn has_fallback_recreate(&self, key: PlayerKey) -> bool {
        self.pending_recreate.contains(&key) && !self.reattach_tasks.contains_key(&key)
    }

    fn should_consume_pending_recreate(&self, key: PlayerKey, force_recreate: bool) -> bool {
        force_recreate || self.has_fallback_recreate(key)
    }

    fn clear_bar_and_reattach(&mut self, key: PlayerKey) -> (Option<PlayerBar>, Option<u32>) {
        self.pending_recreate.remove(&key);
        let cancel_task = self.reattach_tasks.remove(&key).map(|task| task.task_id);
        (self.bars.remove(&key), cancel_task)
    }

    pub(crate) fn drain_for_shutdown(&mut self) -> (HashMap<PlayerKey, Arc<BossBar>>, Vec<u32>) {
        self.pending.clear();
        self.pending_recreate.clear();
        let tasks = mem::take(&mut self.reattach_tasks)
            .into_values()
            .map(|task| task.task_id)
            .collect();
        let bars = mem::take(&mut self.bars)
            .into_iter()
            .map(|(key, bar)| (key, bar.bossbar))
            .collect();
        (bars, tasks)
    }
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
    color: BarColor,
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
        current_color: BarColor,
        next_title: TitleRenderKey,
        next_progress_bits: u32,
        next_color: BarColor,
    ) -> Self {
        Self {
            title_changed: current_title != next_title,
            progress_changed: current_progress_bits != next_progress_bits,
            color_changed: current_color != next_color,
        }
    }

    const fn is_noop(self) -> bool {
        !self.title_changed && !self.progress_changed && !self.color_changed
    }
}

struct RefreshGuard {
    runtime: SharedRuntime,
}

impl RefreshGuard {
    fn try_acquire(runtime: &SharedRuntime) -> Option<Self> {
        let mut slot = lock(runtime);
        let active = slot.active_mut()?;
        if active.bossbars.refresh_in_progress {
            return None;
        }
        active.bossbars.refresh_in_progress = true;
        Some(Self {
            runtime: Arc::clone(runtime),
        })
    }
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        if let Some(active) = lock(&self.runtime).active_mut() {
            active.bossbars.refresh_in_progress = false;
        }
    }
}

struct PlayerSyncGuard {
    runtime: SharedRuntime,
    key: PlayerKey,
    active: bool,
}

impl PlayerSyncGuard {
    fn release(mut self, bossbars: &mut BossBarManager) {
        bossbars.in_flight.remove(&self.key);
        self.active = false;
    }
}

impl Drop for PlayerSyncGuard {
    fn drop(&mut self) {
        if self.active
            && let Some(active) = lock(&self.runtime).active_mut()
        {
            active.bossbars.in_flight.remove(&self.key);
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
                player,
                expected_entity_id,
            },
            PlayerOp::Sync(mut new),
        ) => {
            if expected_entity_id.is_none() {
                new.force_recreate = true;
                if new.remove_handle.is_none() {
                    new.remove_handle = player;
                }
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
        let slot = lock(runtime);
        slot.active().is_some_and(|active| {
            active.persistent_state.has_enabled_players() || !active.bossbars.bars.is_empty()
        })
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
            let mut slot = lock(runtime);
            let Some(active) = slot.active_mut() else {
                return;
            };
            if let Some(bar) = active.bossbars.bars.get_mut(&key) {
                bar.missed_ticks = 0;
            }
            let needs_sync =
                active.persistent_state.is_enabled(key) || active.bossbars.bars.contains_key(&key);
            let needs_recreate = active.bossbars.has_fallback_recreate(key);
            (needs_sync, needs_recreate)
        };
        if !needs_sync {
            continue;
        }
        let entity_id = player_entity_id(&player);
        // WIT Player handles are move-only; fetch a second handle to remove the old bar cleanly.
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
        let mut slot = lock(runtime);
        let Some(active) = slot.active_mut() else {
            return;
        };
        let bossbars = &mut active.bossbars;
        collect_evictions(&mut bossbars.bars, &seen_players, &bossbars.in_flight)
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
        let slot = lock(runtime);
        slot.active().is_some_and(|active| {
            active.persistent_state.is_enabled(key) || active.bossbars.bars.contains_key(&key)
        })
    };
    if !should_sample {
        return;
    }
    let entity_id = player_entity_id(&player);
    // WIT Player handles are move-only; fetch a second handle to remove the old bar cleanly.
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

pub(crate) async fn remove_bar_if_entity_matches(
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
        let mut slot = lock(runtime);
        let Some(active) = slot.active_mut() else {
            return;
        };
        if !active.persistent_state.is_enabled(key) {
            return;
        }
        active.bossbars.pending_recreate.insert(key);
        let generation = active.bossbars.next_reattach_gen;
        active.bossbars.next_reattach_gen = generation.wrapping_add(1);
        let previous_task = active
            .bossbars
            .reattach_tasks
            .remove(&key)
            .map(|task| task.task_id);
        (generation, previous_task)
    };
    if let Some(previous_task) = previous_task {
        scheduler::cancel_task(previous_task);
    }

    let task_runtime = Arc::clone(runtime);
    let task_id = scheduler::schedule_delayed_task(1, move |server| async move {
        // Remove the task id immediately upon firing so cancel_task is never called on a fired id.
        let should_run = {
            let mut slot = lock(&task_runtime);
            let Some(active) = slot.active_mut() else {
                return;
            };
            let matching_gen = active
                .bossbars
                .reattach_tasks
                .get(&key)
                .is_some_and(|task| task.generation == generation);
            if matching_gen {
                active.bossbars.reattach_tasks.remove(&key);
            }
            matching_gen && active.persistent_state.is_enabled(key)
        };
        if !should_run {
            return;
        }
        let Some(player) = server.get_player_by_uuid(player_uuid(key)) else {
            return;
        };
        // WIT Player handles are move-only; fetch a second handle to remove the old bar cleanly.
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
        let mut slot = lock(runtime);
        if let Some(active) = slot.active_mut() {
            let superseded = active
                .bossbars
                .reattach_tasks
                .get(&key)
                .is_some_and(|existing| existing.generation != generation);
            if !active.persistent_state.is_enabled(key) || superseded {
                true
            } else {
                active.bossbars.reattach_tasks.insert(
                    key,
                    ReattachTask {
                        task_id,
                        generation,
                        entity_id,
                    },
                );
                false
            }
        } else {
            true
        }
    };
    if cancel_immediately {
        scheduler::cancel_task(task_id);
    }
}

async fn dispatch_player_op(runtime: &SharedRuntime, key: PlayerKey, op: PlayerOp<Player>) {
    let guard = {
        let mut slot = lock(runtime);
        let Some(active) = slot.active_mut() else {
            return;
        };
        if active.bossbars.in_flight.contains(&key) {
            let merged = match active.bossbars.pending.remove(&key) {
                Some(existing) => coalesce_player_op(existing, op),
                None => op,
            };
            active.bossbars.pending.insert(key, merged);
            return;
        }
        active.bossbars.in_flight.insert(key);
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
            let mut slot = lock(runtime);
            let Some(active) = slot.active_mut() else {
                return;
            };
            if let Some(pending) = active.bossbars.pending.remove(&key) {
                pending
            } else {
                guard.release(&mut active.bossbars);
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
        new_color: Option<BarColor>,
        target_title_key: TitleRenderKey,
        target_progress_bits: u32,
        target_color: BarColor,
    },
    Create {
        old_bar: Option<PlayerBar>,
        bar_id: u64,
        bossbar: Arc<BossBar>,
        progress: f32,
        title_key: TitleRenderKey,
        progress_bits: u32,
        color: BarColor,
    },
}

async fn execute_player_op(key: PlayerKey, op: PlayerOp<Player>, runtime: &SharedRuntime) {
    match op {
        PlayerOp::Remove {
            player,
            expected_entity_id,
        } => {
            let (removed_bar, cancel_task) = {
                let mut slot = lock(runtime);
                let Some(active) = slot.active_mut() else {
                    return;
                };
                remove_bar_and_matching_reattach(&mut active.bossbars, key, expected_entity_id)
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

fn remove_bar_and_matching_reattach(
    bossbars: &mut BossBarManager,
    key: PlayerKey,
    expected_entity_id: Option<u32>,
) -> (Option<PlayerBar>, Option<u32>) {
    remove_bar_and_matching_reattach_parts(
        &mut bossbars.bars,
        &mut bossbars.pending_recreate,
        &mut bossbars.reattach_tasks,
        key,
        expected_entity_id,
    )
}

fn remove_bar_and_matching_reattach_parts<B>(
    bars: &mut HashMap<PlayerKey, PlayerBar<B>>,
    pending_recreate: &mut HashSet<PlayerKey>,
    reattach_tasks: &mut HashMap<PlayerKey, ReattachTask>,
    key: PlayerKey,
    expected_entity_id: Option<u32>,
) -> (Option<PlayerBar<B>>, Option<u32>) {
    let removed_bar = remove_matching_bar(bars, key, expected_entity_id);
    let newer_session_active = expected_entity_id.is_some_and(|leaving_eid| {
        bars.get(&key)
            .is_some_and(|bar| bar.entity_id != leaving_eid)
    });
    if newer_session_active {
        return (removed_bar, None);
    }
    let cancel_reattach = reattach_tasks
        .get(&key)
        .is_some_and(|task| expected_entity_id.is_none_or(|eid| task.entity_id == eid));
    let cancel_task = if cancel_reattach {
        pending_recreate.remove(&key);
        reattach_tasks.remove(&key).map(|task| task.task_id)
    } else {
        if expected_entity_id.is_none() || !reattach_tasks.contains_key(&key) {
            pending_recreate.remove(&key);
        }
        None
    };
    (removed_bar, cancel_task)
}

async fn execute_sync_request(key: PlayerKey, req: SyncRequest<Player>, runtime: &SharedRuntime) {
    let (should_show, config) = {
        let slot = lock(runtime);
        let Some(active) = slot.active() else {
            return;
        };
        (
            active.persistent_state.is_enabled(key),
            Arc::clone(&active.config),
        )
    };
    if !should_show
        || (!req.permission_verified
            && !req
                .player
                .has_permission(PERMISSION_TOGGLE.to_string())
                .await)
    {
        clear_bar_and_reattach(key, Some(req.player), runtime).await;
        return;
    }

    let ping = req.player.get_ping();
    let planned = {
        let mut slot = lock(runtime);
        match slot.active_mut() {
            Some(active) => plan_bar_action(active, key, &req, &config, ping),
            None => PlannedBarAction::Noop,
        }
    };
    apply_planned_bar_action(key, req, planned, runtime).await;
}

async fn clear_bar_and_reattach(key: PlayerKey, player: Option<Player>, runtime: &SharedRuntime) {
    let (old_bar, cancel_task) = {
        let mut slot = lock(runtime);
        let Some(active) = slot.active_mut() else {
            return;
        };
        active.bossbars.clear_bar_and_reattach(key)
    };
    if let Some(task_id) = cancel_task {
        scheduler::cancel_task(task_id);
    }
    if let Some(bar) = old_bar {
        remove_bossbar(&bar.bossbar, player).await;
    }
}

fn plan_bar_action(
    active: &mut ActiveRuntime,
    key: PlayerKey,
    req: &SyncRequest<Player>,
    config: &Config,
    ping: u32,
) -> PlannedBarAction {
    if !active.persistent_state.is_enabled(key) {
        let (old_bar, cancel_task) = active.bossbars.clear_bar_and_reattach(key);
        return PlannedBarAction::RemoveAndStop {
            old_bar,
            cancel_task,
        };
    }

    let metric = active.persistent_state.metric(key, config.bar.metric);
    let snapshot = DisplaySnapshot::new(req.raw_tps, req.mspt, ping, config, metric);
    let title_key = snapshot.title_key();
    let progress = snapshot.progress;
    let progress_bits = progress.to_bits();
    let color = snapshot.bar_color();
    let consume_pending_recreate = active
        .bossbars
        .should_consume_pending_recreate(key, req.force_recreate);
    let needs_recreate = consume_pending_recreate
        || active
            .bossbars
            .bars
            .get(&key)
            .is_some_and(|bar| bar.entity_id != req.entity_id);

    if !needs_recreate && let Some(entry) = active.bossbars.bars.get_mut(&key) {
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
        let new_title = diff.title_changed.then(|| snapshot.title());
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

    let old_bar = active.bossbars.bars.remove(&key);
    if consume_pending_recreate {
        active.bossbars.pending_recreate.remove(&key);
    }
    let title = snapshot.title();
    let bar_id = active.bossbars.next_bar_id;
    active.bossbars.next_bar_id = bar_id.wrapping_add(1);
    let bossbar = Arc::new(BossBar::new(
        title,
        color.to_bossbar_color(),
        BossBarDivision::NoDivision,
    ));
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
                bossbar.set_color(color.to_bossbar_color()).await;
            }
            let mut slot = lock(runtime);
            if let Some(active) = slot.active_mut()
                && let Some(entry) = active.bossbars.bars.get_mut(&key)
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
                let mut slot = lock(runtime);
                if let Some(active) = slot.active_mut()
                    && active.persistent_state.is_enabled(key)
                {
                    active.bossbars.bars.insert(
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
                    let handle = slot.active_mut().and_then(|active| {
                        match active.bossbars.pending.get_mut(&key) {
                            Some(PlayerOp::Remove { player, .. }) => player.take(),
                            _ => None,
                        }
                    });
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

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, HashSet},
        fs,
    };

    use super::{
        BarUpdateDiff, BossBarManager, MISSING_BAR_GRACE_TICKS, PlayerBar, PlayerOp, ReattachTask,
        RefreshGuard, SyncRequest, coalesce_player_op, collect_evictions, remove_matching_bar,
    };
    use crate::{
        config::{BarMetric, Config},
        display::{BarColor, DisplaySnapshot},
        runtime::{lock, new_shared_runtime, poll_ready, shutdown},
        state::{PersistentState, PlayerKey, StateStore},
        storage::temporary_directory,
    };

    fn sample_bar(id: u64, entity_id: u32) -> PlayerBar<()> {
        let config = Config::default();
        let snapshot = DisplaySnapshot::new(20.0, 20.0, 10, &config, BarMetric::Mspt);
        PlayerBar {
            id,
            entity_id,
            bossbar: (),
            title_key: snapshot.title_key(),
            progress_bits: snapshot.progress.to_bits(),
            color: snapshot.bar_color(),
            missed_ticks: 0,
        }
    }

    #[test]
    fn refresh_guard_prevents_overlap_and_blocks_during_shutdown() -> Result<(), String> {
        let directory = temporary_directory("guard");
        let runtime = new_shared_runtime();
        assert!(RefreshGuard::try_acquire(&runtime).is_none());

        lock(&runtime).activate(
            Config::default(),
            PersistentState::default(),
            StateStore::new(&directory),
            false,
        );

        let guard = RefreshGuard::try_acquire(&runtime);
        assert!(guard.is_some());
        assert!(RefreshGuard::try_acquire(&runtime).is_none());
        drop(guard);
        assert!(RefreshGuard::try_acquire(&runtime).is_some());

        let (_, _, save_result) = poll_ready(shutdown(&runtime)).map_err(str::to_string)?;
        save_result?;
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

        assert_eq!(collect_evictions(&mut bars, &seen, &empty), Vec::new());
        assert_eq!(bars[&key].missed_ticks, 0);

        assert_eq!(collect_evictions(&mut bars, &empty, &seen), Vec::new());
        assert_eq!(bars[&key].missed_ticks, 0);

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

        assert!(remove_matching_bar(&mut bars, key, Some(100)).is_none());
        assert!(bars.contains_key(&key));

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

        let stale_leave = PlayerOp::Remove {
            player: Some("old-session"),
            expected_entity_id: Some(10),
        };
        let after_stale = coalesce_player_op(PlayerOp::Sync(req), stale_leave);
        assert!(matches!(
            after_stale,
            PlayerOp::Sync(SyncRequest { entity_id: 20, .. })
        ));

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
            a.title_key(),
            a.progress.to_bits(),
            a.bar_color(),
            b.title_key(),
            b.progress.to_bits(),
            b.bar_color(),
        );
        assert!(diff_noop.is_noop());

        let c = DisplaySnapshot::new(20.0, 40.0, 10, &config, BarMetric::Tps);
        let diff_color_and_title = BarUpdateDiff::compute(
            a.title_key(),
            a.progress.to_bits(),
            a.bar_color(),
            c.title_key(),
            c.progress.to_bits(),
            c.bar_color(),
        );
        assert!(diff_color_and_title.title_changed);
        assert!(!diff_color_and_title.progress_changed);
        assert!(diff_color_and_title.color_changed);
        assert_eq!(c.bar_color(), BarColor::Yellow);
    }

    #[test]
    fn pending_recreate_waits_for_delayed_task_and_falls_back_after_miss() {
        let key = PlayerKey { high: 11, low: 22 };
        let mut manager = BossBarManager::new();

        manager.pending_recreate.insert(key);
        manager.reattach_tasks.insert(
            key,
            ReattachTask {
                task_id: 7,
                generation: 1,
                entity_id: 42,
            },
        );

        assert!(!manager.has_fallback_recreate(key));
        assert!(!manager.should_consume_pending_recreate(key, false));
        assert!(manager.pending_recreate.contains(&key));

        assert!(manager.should_consume_pending_recreate(key, true));

        manager.reattach_tasks.remove(&key);
        assert!(manager.has_fallback_recreate(key));
        assert!(manager.should_consume_pending_recreate(key, false));
    }

    #[test]
    fn missed_reattach_then_leave_clears_pending_recreate_without_affecting_newer_session() {
        use super::remove_bar_and_matching_reattach_parts;

        let key = PlayerKey { high: 12, low: 34 };

        // Missed reattach left pending_recreate set without a queued task; matching leave clears it.
        let mut bars = HashMap::from([(key, sample_bar(1, 50))]);
        let mut pending_recreate = HashSet::from([key]);
        let mut reattach_tasks = HashMap::new();
        let (removed, cancelled) = remove_bar_and_matching_reattach_parts(
            &mut bars,
            &mut pending_recreate,
            &mut reattach_tasks,
            key,
            Some(50),
        );
        assert!(removed.is_some());
        assert_eq!(cancelled, None);
        assert!(!pending_recreate.contains(&key));

        // Stale leave from old entity 50 must not clear newer session 60's bar or pending_recreate.
        let mut bars = HashMap::from([(key, sample_bar(2, 60))]);
        let mut pending_recreate = HashSet::from([key]);
        let mut reattach_tasks = HashMap::new();
        let (removed, cancelled) = remove_bar_and_matching_reattach_parts(
            &mut bars,
            &mut pending_recreate,
            &mut reattach_tasks,
            key,
            Some(50),
        );
        assert!(removed.is_none());
        assert_eq!(cancelled, None);
        assert!(bars.contains_key(&key));
        assert!(pending_recreate.contains(&key));

        // Leave with no active bar and no queued reattach task clears stale pending_recreate.
        let mut bars = HashMap::<PlayerKey, PlayerBar<()>>::new();
        let mut pending_recreate = HashSet::from([key]);
        let mut reattach_tasks = HashMap::new();
        let (removed, cancelled) = remove_bar_and_matching_reattach_parts(
            &mut bars,
            &mut pending_recreate,
            &mut reattach_tasks,
            key,
            Some(50),
        );
        assert!(removed.is_none());
        assert_eq!(cancelled, None);
        assert!(!pending_recreate.contains(&key));

        // Stale leave from old entity 50 must preserve a newer session 60's queued reattach task.
        let mut bars = HashMap::<PlayerKey, PlayerBar<()>>::new();
        let mut pending_recreate = HashSet::from([key]);
        let mut reattach_tasks = HashMap::from([(
            key,
            ReattachTask {
                task_id: 99,
                generation: 2,
                entity_id: 60,
            },
        )]);
        let (removed, cancelled) = remove_bar_and_matching_reattach_parts(
            &mut bars,
            &mut pending_recreate,
            &mut reattach_tasks,
            key,
            Some(50),
        );
        assert!(removed.is_none());
        assert_eq!(cancelled, None);
        assert!(pending_recreate.contains(&key));
        assert!(reattach_tasks.contains_key(&key));
    }

    #[test]
    fn coalesce_unconditional_remove_then_sync_forwards_remove_handle() -> Result<(), String> {
        let disable = PlayerOp::Remove {
            player: Some("old-player-handle"),
            expected_entity_id: None,
        };
        let reenable = PlayerOp::Sync(SyncRequest {
            player: "new-player-handle",
            entity_id: 20,
            remove_handle: None,
            raw_tps: 20.0,
            mspt: 15.0,
            permission_verified: true,
            force_recreate: false,
        });
        let merged = coalesce_player_op(disable, reenable);
        let PlayerOp::Sync(req) = merged else {
            return Err("expected coalesced Sync".to_string());
        };
        assert!(req.force_recreate);
        assert_eq!(req.remove_handle, Some("old-player-handle"));
        assert_eq!(req.player, "new-player-handle");
        Ok(())
    }

    #[test]
    fn coalesce_covers_all_remove_and_session_sync_combinations() -> Result<(), String> {
        // (Remove(Some), Remove(None)) upgrades to unconditional Remove keeping latest handle.
        let merged = coalesce_player_op(
            PlayerOp::Remove {
                player: Some("a"),
                expected_entity_id: Some(10),
            },
            PlayerOp::Remove {
                player: Some("b"),
                expected_entity_id: None,
            },
        );
        assert!(matches!(
            merged,
            PlayerOp::Remove {
                player: Some("b"),
                expected_entity_id: None
            }
        ));

        // (Remove(None), Remove(Some)) remains unconditional and falls back to existing handle.
        let merged = coalesce_player_op(
            PlayerOp::Remove {
                player: Some("a"),
                expected_entity_id: None,
            },
            PlayerOp::Remove {
                player: None,
                expected_entity_id: Some(10),
            },
        );
        assert!(matches!(
            merged,
            PlayerOp::Remove {
                player: Some("a"),
                expected_entity_id: None
            }
        ));

        // (Remove(Some(10)), Sync(entity 20)) does NOT force recreate or reuse stale handle.
        let merged = coalesce_player_op(
            PlayerOp::Remove {
                player: Some("old"),
                expected_entity_id: Some(10),
            },
            PlayerOp::Sync(SyncRequest {
                player: "new",
                entity_id: 20,
                remove_handle: None,
                raw_tps: 20.0,
                mspt: 15.0,
                permission_verified: false,
                force_recreate: false,
            }),
        );
        let PlayerOp::Sync(req) = merged else {
            return Err("expected Sync after session-scoped Remove".to_string());
        };
        assert!(!req.force_recreate);
        assert_eq!(req.remove_handle, None);

        // (Sync(entity 20), Remove(Some(20), None)) retains Sync's player handle for removal.
        let merged = coalesce_player_op(
            PlayerOp::Sync(req),
            PlayerOp::Remove {
                player: None,
                expected_entity_id: Some(20),
            },
        );
        assert!(matches!(
            merged,
            PlayerOp::Remove {
                player: Some("new"),
                expected_entity_id: Some(20)
            }
        ));
        Ok(())
    }
}
