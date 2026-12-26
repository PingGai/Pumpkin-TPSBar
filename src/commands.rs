use pumpkin_plugin_api::{
    Server,
    command::{Command, CommandError, CommandNode, CommandSender, ConsumedArgs},
    commands::CommandHandler,
    text::{NamedColor, TextComponent},
};

use crate::{
    config::BarMetric,
    i18n::diagnostic,
    runtime::{
        PERMISSION_NODE, SharedRuntime, lock, player_key, refresh_player_verified,
        remove_bar_for_player,
    },
};

pub fn build(runtime: SharedRuntime) -> Command {
    let by = CommandNode::literal("by")
        .then(CommandNode::literal("mspt").execute(SetMetricHandler {
            runtime: runtime.clone(),
            metric: BarMetric::Mspt,
        }))
        .then(CommandNode::literal("tps").execute(SetMetricHandler {
            runtime: runtime.clone(),
            metric: BarMetric::Tps,
        }))
        .then(CommandNode::literal("ping").execute(SetMetricHandler {
            runtime: runtime.clone(),
            metric: BarMetric::Ping,
        }));
    let description = {
        let state = lock(&runtime);
        state.localizer.message(
            &state.config.fallback_locale,
            &state.config.fallback_locale,
            "player.command.description",
            &[],
        )
    };
    Command::new(&["tpsbar".into()], &description)
        .execute(ToggleHandler {
            runtime: runtime.clone(),
            show_hint: false,
        })
        .then(CommandNode::literal("empty=toggle").execute(ToggleHandler {
            runtime,
            show_hint: true,
        }))
        .then(by)
}

struct ToggleHandler {
    runtime: SharedRuntime,
    show_hint: bool,
}

impl CommandHandler for ToggleHandler {
    async fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if !lock(&self.runtime).is_ready() {
            return Err(unavailable_error(&self.runtime, &sender));
        }
        if !sender.has_permission(PERMISSION_NODE.to_string()).await {
            return Err(CommandError::CommandFailed(colored_message(
                &sender_message(&self.runtime, &sender, "player.error.permission_denied"),
                NamedColor::Red,
            )));
        }
        let Some(player) = sender.as_player() else {
            return Err(CommandError::CommandFailed(colored_message(
                &diagnostic(
                    &lock(&self.runtime).config.fallback_locale,
                    "command.player_only",
                    &[],
                ),
                NamedColor::Red,
            )));
        };
        let key = player_key(&player);
        let locale = player.get_locale();
        let enabled = {
            let mut state = lock(&self.runtime);
            if !state.is_ready() {
                return Err(CommandError::CommandFailed(colored_message(
                    &state.localizer.message(
                        &locale,
                        &state.config.fallback_locale,
                        "player.error.unavailable",
                        &[],
                    ),
                    NamedColor::Red,
                )));
            }
            let enabled = state.persistent_state.toggle(key);
            let store = state.state_store.clone();
            if let Err(error) = store.save(&state.persistent_state) {
                let _ = state.persistent_state.toggle(key);
                tracing::warn!(%error, "{}", diagnostic(&state.config.fallback_locale, "state.save_failed", &[]));
                return Err(CommandError::CommandFailed(colored_message(
                    &state.localizer.message(
                        &locale,
                        &state.config.fallback_locale,
                        "player.error.state_save",
                        &[],
                    ),
                    NamedColor::Red,
                )));
            }
            state.mark_state_clean();
            enabled
        };
        let message = {
            let state = lock(&self.runtime);
            let mut message = state.localizer.message(
                &locale,
                &state.config.fallback_locale,
                if enabled {
                    "player.command.enabled"
                } else {
                    "player.command.disabled"
                },
                &[],
            );
            if self.show_hint {
                message.push(' ');
                message.push_str(state.localizer.text(
                    &locale,
                    &state.config.fallback_locale,
                    "player.command.empty_hint",
                ));
            }
            message
        };
        if enabled {
            refresh_player_verified(&server, player, &self.runtime).await;
        } else {
            remove_bar_for_player(&self.runtime, key, player).await;
        }
        sender.send_message(colored_message(
            &message,
            if enabled {
                NamedColor::Green
            } else {
                NamedColor::Gray
            },
        ));
        Ok(i32::from(enabled))
    }
}

struct SetMetricHandler {
    runtime: SharedRuntime,
    metric: BarMetric,
}

impl CommandHandler for SetMetricHandler {
    async fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if !lock(&self.runtime).is_ready() {
            return Err(unavailable_error(&self.runtime, &sender));
        }
        if !sender.has_permission(PERMISSION_NODE.to_string()).await {
            return Err(CommandError::CommandFailed(colored_message(
                &sender_message(&self.runtime, &sender, "player.error.permission_denied"),
                NamedColor::Red,
            )));
        }
        let Some(player) = sender.as_player() else {
            return Err(CommandError::CommandFailed(colored_message(
                &diagnostic(
                    &lock(&self.runtime).config.fallback_locale,
                    "command.player_only",
                    &[],
                ),
                NamedColor::Red,
            )));
        };
        let key = player_key(&player);
        let locale = player.get_locale();
        let (message, is_enabled) = {
            let mut state = lock(&self.runtime);
            if !state.is_ready() {
                return Err(CommandError::CommandFailed(colored_message(
                    &state.localizer.message(
                        &locale,
                        &state.config.fallback_locale,
                        "player.error.unavailable",
                        &[],
                    ),
                    NamedColor::Red,
                )));
            }
            if state.persistent_state.metric_override(key) != Some(self.metric) {
                let previous = state.persistent_state.set_metric(key, self.metric);
                let store = state.state_store.clone();
                if let Err(error) = store.save(&state.persistent_state) {
                    state.persistent_state.restore_metric(key, previous);
                    tracing::warn!(%error, "{}", diagnostic(&state.config.fallback_locale, "state.save_failed", &[]));
                    return Err(CommandError::CommandFailed(colored_message(
                        &state.localizer.message(
                            &locale,
                            &state.config.fallback_locale,
                            "player.error.state_save",
                            &[],
                        ),
                        NamedColor::Red,
                    )));
                }
                state.mark_state_clean();
            }
            let metric_label = state.localizer.text(
                &locale,
                &state.config.fallback_locale,
                self.metric.translation_key(),
            );
            let message = state.localizer.message(
                &locale,
                &state.config.fallback_locale,
                "player.command.metric_set",
                &[("metric", metric_label)],
            );
            (message, state.persistent_state.is_enabled(key))
        };
        if is_enabled {
            refresh_player_verified(&server, player, &self.runtime).await;
        }
        sender.send_message(colored_message(&message, NamedColor::Green));
        Ok(1)
    }
}

impl BarMetric {
    const fn translation_key(self) -> &'static str {
        match self {
            Self::Mspt => "player.metric.mspt",
            Self::Tps => "player.metric.tps",
            Self::Ping => "player.metric.ping",
        }
    }
}

fn unavailable_error(runtime: &SharedRuntime, sender: &CommandSender) -> CommandError {
    CommandError::CommandFailed(colored_message(
        &sender_message(runtime, sender, "player.error.unavailable"),
        NamedColor::Red,
    ))
}

fn sender_message(runtime: &SharedRuntime, sender: &CommandSender, key: &str) -> String {
    let locale = sender.as_player().map(|player| player.get_locale());
    let state = lock(runtime);
    state.localizer.message(
        locale.as_deref().unwrap_or(&state.config.fallback_locale),
        &state.config.fallback_locale,
        key,
        &[],
    )
}

fn colored_message(message: &str, color: NamedColor) -> TextComponent {
    TextComponent::text(message).color_named(color)
}
