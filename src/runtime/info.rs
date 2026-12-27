//! Paced `/tpsbar info` playback with per-player overlap protection and clean task cancellation.

use std::{collections::HashMap, mem, sync::Arc};

use pumpkin_plugin_api::{
    command::CommandSender,
    player::Player,
    scheduler,
    text::{NamedColor, TextComponent},
};

use crate::{
    i18n::{self, Language},
    runtime::{SharedRuntime, lock, player_entity_id, player_uuid},
    state::PlayerKey,
};

pub struct InfoLine {
    pub key: &'static str,
    pub delay_ticks: u64,
    pub color: NamedColor,
    pub italic: bool,
}

/// 10-line author note script totaling 284 ticks (14.2 s at 20 TPS).
pub const INFO_SCRIPT: [InfoLine; 10] = [
    InfoLine {
        key: "info.line_01",
        delay_ticks: 0,
        color: NamedColor::Gold,
        italic: false,
    },
    InfoLine {
        key: "info.line_02",
        delay_ticks: 24,
        color: NamedColor::Gray,
        italic: false,
    },
    InfoLine {
        key: "info.line_03",
        delay_ticks: 22,
        color: NamedColor::Gray,
        italic: false,
    },
    InfoLine {
        key: "info.line_04",
        delay_ticks: 40,
        color: NamedColor::White,
        italic: false,
    },
    InfoLine {
        key: "info.line_05",
        delay_ticks: 28,
        color: NamedColor::DarkGray,
        italic: true,
    },
    InfoLine {
        key: "info.line_06",
        delay_ticks: 32,
        color: NamedColor::White,
        italic: false,
    },
    InfoLine {
        key: "info.line_07",
        delay_ticks: 50,
        color: NamedColor::Gray,
        italic: false,
    },
    InfoLine {
        key: "info.line_08",
        delay_ticks: 28,
        color: NamedColor::DarkGray,
        italic: true,
    },
    InfoLine {
        key: "info.line_09",
        delay_ticks: 30,
        color: NamedColor::Gray,
        italic: false,
    },
    InfoLine {
        key: "info.line_10",
        delay_ticks: 30,
        color: NamedColor::Gold,
        italic: true,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartInfoResult {
    Started,
    AlreadyPlaying,
    Unavailable,
}

struct InfoPlayback {
    task_id: Option<u32>,
    entity_id: u32,
    generation: u64,
}

#[derive(Default)]
pub(crate) struct InfoPlaybackManager {
    next_generation: u64,
    active: HashMap<PlayerKey, InfoPlayback>,
}

enum BeginOutcome {
    Started {
        generation: u64,
        stale_task: Option<u32>,
    },
    AlreadyPlaying,
}

impl InfoPlaybackManager {
    fn begin(&mut self, key: PlayerKey, entity_id: u32) -> BeginOutcome {
        if let Some(existing) = self.active.get(&key)
            && existing.entity_id == entity_id
        {
            return BeginOutcome::AlreadyPlaying;
        }
        let stale_task = self.active.remove(&key).and_then(|entry| entry.task_id);
        let generation = self.next_generation;
        self.next_generation = generation.wrapping_add(1);
        self.active.insert(
            key,
            InfoPlayback {
                task_id: None,
                entity_id,
                generation,
            },
        );
        BeginOutcome::Started {
            generation,
            stale_task,
        }
    }

    fn attach_task(&mut self, key: PlayerKey, generation: u64, task_id: u32) -> bool {
        let Some(entry) = self.active.get_mut(&key) else {
            return false;
        };
        if entry.generation != generation {
            return false;
        }
        entry.task_id = Some(task_id);
        true
    }

    /// Marks the currently firing delayed task as consumed so `cancel_task` is never
    /// invoked on an already-fired host task ID. Returns `true` if playback should proceed.
    fn on_task_fired(&mut self, key: PlayerKey, generation: u64, is_last_line: bool) -> bool {
        let Some(entry) = self.active.get_mut(&key) else {
            return false;
        };
        if entry.generation != generation {
            return false;
        }
        entry.task_id = None;
        if is_last_line {
            self.active.remove(&key);
        }
        true
    }

    fn finish_if_generation_matches(&mut self, key: PlayerKey, generation: u64) {
        if self
            .active
            .get(&key)
            .is_some_and(|entry| entry.generation == generation)
        {
            self.active.remove(&key);
        }
    }

    fn cancel_matching(&mut self, key: PlayerKey, entity_id: u32) -> Option<u32> {
        let matches = self
            .active
            .get(&key)
            .is_some_and(|entry| entry.entity_id == entity_id);
        if matches {
            self.active.remove(&key).and_then(|entry| entry.task_id)
        } else {
            None
        }
    }

    pub(crate) fn drain_pending_tasks(&mut self) -> Vec<u32> {
        mem::take(&mut self.active)
            .into_values()
            .filter_map(|entry| entry.task_id)
            .collect()
    }
}

pub fn send_immediately(sender: &CommandSender, language: Language) {
    for line in &INFO_SCRIPT {
        sender.send_message(format_line(language, line));
    }
}

pub fn start_for_player(
    runtime: &SharedRuntime,
    key: PlayerKey,
    player: &Player,
    language: Language,
) -> StartInfoResult {
    let entity_id = player_entity_id(player);
    let (generation, stale_task) = {
        let mut slot = lock(runtime);
        let Some(active) = slot.active_mut() else {
            return StartInfoResult::Unavailable;
        };
        match active.info.begin(key, entity_id) {
            BeginOutcome::AlreadyPlaying => return StartInfoResult::AlreadyPlaying,
            BeginOutcome::Started {
                generation,
                stale_task,
            } => (generation, stale_task),
        }
    };
    if let Some(task_id) = stale_task {
        scheduler::cancel_task(task_id);
    }

    player.send_system_message(format_line(language, &INFO_SCRIPT[0]), false);
    schedule_next_line(runtime, key, entity_id, generation, language, 1);
    StartInfoResult::Started
}

pub fn cancel_if_entity_matches(runtime: &SharedRuntime, key: PlayerKey, entity_id: u32) {
    let task_id = {
        let mut slot = lock(runtime);
        slot.active_mut()
            .and_then(|active| active.info.cancel_matching(key, entity_id))
    };
    if let Some(task_id) = task_id {
        scheduler::cancel_task(task_id);
    }
}

fn schedule_next_line(
    runtime: &SharedRuntime,
    key: PlayerKey,
    entity_id: u32,
    generation: u64,
    language: Language,
    index: usize,
) {
    let Some(line) = INFO_SCRIPT.get(index) else {
        return;
    };
    let is_last_line = index + 1 >= INFO_SCRIPT.len();
    let task_runtime = Arc::clone(runtime);
    let task_id = scheduler::schedule_delayed_task(line.delay_ticks, move |server| async move {
        let should_run = {
            let mut slot = lock(&task_runtime);
            slot.active_mut()
                .is_some_and(|active| active.info.on_task_fired(key, generation, is_last_line))
        };
        if !should_run {
            return;
        }
        let Some(player) = server.get_player_by_uuid(player_uuid(key)) else {
            if let Some(active) = lock(&task_runtime).active_mut() {
                active.info.finish_if_generation_matches(key, generation);
            }
            return;
        };
        if player_entity_id(&player) != entity_id {
            if let Some(active) = lock(&task_runtime).active_mut() {
                active.info.finish_if_generation_matches(key, generation);
            }
            return;
        }
        player.send_system_message(format_line(language, line), false);
        if !is_last_line {
            schedule_next_line(
                &task_runtime,
                key,
                entity_id,
                generation,
                language,
                index + 1,
            );
        }
    });

    let attached = {
        let mut slot = lock(runtime);
        slot.active_mut()
            .is_some_and(|active| active.info.attach_task(key, generation, task_id))
    };
    if !attached {
        scheduler::cancel_task(task_id);
    }
}

fn format_line(language: Language, line: &InfoLine) -> TextComponent {
    let component = TextComponent::text(i18n::player(language, line.key)).color_named(line.color);
    if line.italic {
        component.italic(true)
    } else {
        component
    }
}

#[cfg(test)]
mod tests {
    use super::{BeginOutcome, INFO_SCRIPT, InfoPlaybackManager};
    use crate::state::PlayerKey;

    #[test]
    fn info_script_has_expected_cadence() {
        assert_eq!(INFO_SCRIPT.len(), 10);
        assert_eq!(INFO_SCRIPT[0].delay_ticks, 0);
        let total_ticks: u64 = INFO_SCRIPT.iter().map(|line| line.delay_ticks).sum();
        assert_eq!(total_ticks, 284);
    }

    #[test]
    fn playback_manager_blocks_overlap_and_never_cancels_fired_tasks() -> Result<(), String> {
        let key = PlayerKey { high: 1, low: 2 };
        let mut manager = InfoPlaybackManager::default();

        let BeginOutcome::Started {
            generation,
            stale_task,
        } = manager.begin(key, 100)
        else {
            return Err("expected Started".to_string());
        };
        assert_eq!(stale_task, None);
        assert!(manager.attach_task(key, generation, 42));

        // Same entity cannot overlap an active playback.
        assert!(matches!(
            manager.begin(key, 100),
            BeginOutcome::AlreadyPlaying
        ));

        // Stale leave from another entity does not cancel active playback.
        assert_eq!(manager.cancel_matching(key, 99), None);

        // Once fired, task_id is cleared immediately so cancel_matching returns None.
        assert!(manager.on_task_fired(key, generation, false));
        assert_eq!(manager.cancel_matching(key, 100), None);

        // Starting again for a new session supersedes any stale pending task.
        let BeginOutcome::Started {
            generation: gen2, ..
        } = manager.begin(key, 200)
        else {
            return Err("expected Started for new session".to_string());
        };
        assert!(manager.attach_task(key, gen2, 77));
        let BeginOutcome::Started {
            generation: gen3,
            stale_task: replaced,
        } = manager.begin(key, 201)
        else {
            return Err("expected Started for newer entity".to_string());
        };
        assert_eq!(replaced, Some(77));
        assert!(manager.attach_task(key, gen3, 88));

        // Firing the last line clears the playback completely.
        assert!(manager.on_task_fired(key, gen3, true));
        assert_eq!(manager.drain_pending_tasks(), Vec::<u32>::new());
        Ok(())
    }

    #[test]
    fn playback_manager_guards_generations_isolates_players_and_drains_on_unload()
    -> Result<(), String> {
        let alice = PlayerKey { high: 1, low: 1 };
        let bob = PlayerKey { high: 2, low: 2 };
        let mut manager = InfoPlaybackManager::default();

        // Unknown player cannot attach a task.
        assert!(!manager.attach_task(alice, 0, 10));

        let BeginOutcome::Started {
            generation: alice_gen,
            ..
        } = manager.begin(alice, 100)
        else {
            return Err("expected Started for Alice".to_string());
        };
        let BeginOutcome::Started {
            generation: bob_gen,
            ..
        } = manager.begin(bob, 200)
        else {
            return Err("expected Started for Bob".to_string());
        };

        // Wrong generation is rejected on attach and ignored on finish.
        assert!(!manager.attach_task(alice, alice_gen.wrapping_add(1), 11));
        assert!(manager.attach_task(alice, alice_gen, 12));
        assert!(manager.attach_task(bob, bob_gen, 22));
        manager.finish_if_generation_matches(alice, alice_gen.wrapping_add(1));

        // Mid-speech cancel returns Alice's task_id at most once and never affects Bob.
        assert_eq!(manager.cancel_matching(alice, 100), Some(12));
        assert_eq!(manager.cancel_matching(alice, 100), None);

        // Start a third player whose task already fired (task_id = None), then drain on unload.
        let carol = PlayerKey { high: 3, low: 3 };
        let BeginOutcome::Started {
            generation: carol_gen,
            ..
        } = manager.begin(carol, 300)
        else {
            return Err("expected Started for Carol".to_string());
        };
        assert!(manager.attach_task(carol, carol_gen, 33));
        assert!(manager.on_task_fired(carol, carol_gen, false));
        // Stale generation finish does not disturb Carol; matching generation clears her cleanly.
        manager.finish_if_generation_matches(carol, carol_gen.wrapping_add(1));
        assert!(matches!(
            manager.begin(carol, 300),
            BeginOutcome::AlreadyPlaying
        ));
        manager.finish_if_generation_matches(carol, carol_gen);

        // Only Bob's still-pending task is drained for cancellation on unload.
        assert_eq!(manager.drain_pending_tasks(), vec![22]);
        assert_eq!(manager.drain_pending_tasks(), Vec::<u32>::new());
        Ok(())
    }
}
