//! `/tpsbar` command tree, shared permission/sender guards, tab-completion,
//! and subcommand execution handlers.

use pumpkin_plugin_api::{
    Server,
    command::{
        Arg, ArgumentType, Command, CommandError, CommandNode, CommandSender, CommandSuggestion,
        CommandSuggestions, ConsumedArgs, StringType, SuggestionRequest,
    },
    commands::{CommandHandler, CommandSuggestionHandler},
    player::Player,
    text::{NamedColor, TextComponent},
};

use crate::{
    config::BarMetric,
    i18n::{self, Language, parse_locale},
    runtime::{
        MutationError, PERMISSION_HELP, PERMISSION_INFO, PERMISSION_LANGUAGE, PERMISSION_TOGGLE,
        SharedRuntime, info, lock, player_key, refresh_player_verified, remove_bar_for_player,
    },
    state::PlayerKey,
};

const LANGUAGE_ARG: &str = "code";
const LANGUAGES_PER_LINE: usize = 3;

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

    let language = CommandNode::literal("language")
        .execute(LanguageListHandler {
            runtime: runtime.clone(),
        })
        .then(
            CommandNode::argument(LANGUAGE_ARG, &ArgumentType::String(StringType::SingleWord))
                .suggest(LanguageSuggestionHandler {
                    runtime: runtime.clone(),
                })
                .execute(SetLanguageHandler {
                    runtime: runtime.clone(),
                }),
        );

    let help = CommandNode::literal("help").execute(HelpHandler {
        runtime: runtime.clone(),
    });
    let info = CommandNode::literal("info").execute(InfoHandler {
        runtime: runtime.clone(),
    });

    let description = {
        let fallback = lock(&runtime).fallback_language();
        i18n::player(fallback, "command.description")
    };

    Command::new(&["tpsbar".into()], description)
        .execute(ToggleHandler {
            runtime: runtime.clone(),
            show_hint: false,
        })
        .then(CommandNode::literal("empty=toggle").execute(ToggleHandler {
            runtime,
            show_hint: true,
        }))
        .then(by)
        .then(language)
        .then(help)
        .then(info)
}

struct PlayerContext {
    player: Player,
    key: PlayerKey,
    client_locale: String,
    language: Language,
}

enum AuthorizedSender {
    Player(PlayerContext),
    Console { language: Language },
}

async fn authorize_sender(
    runtime: &SharedRuntime,
    sender: &CommandSender,
    permission: &str,
) -> Option<AuthorizedSender> {
    let initial_language = {
        let slot = lock(runtime);
        let language = resolve_sender_language(&slot, sender);
        if !slot.is_ready() {
            drop(slot);
            send_error(sender, i18n::player(language, "error.unavailable"));
            return None;
        }
        language
    };

    if !sender.has_permission(permission.to_string()).await {
        send_error(
            sender,
            i18n::player(initial_language, "error.permission_denied"),
        );
        return None;
    }

    if let Some(player) = sender.as_player() {
        let key = player_key(&player);
        let client_locale = player.get_locale();
        let slot = lock(runtime);
        let language = slot.resolve_player_language(key, &client_locale);
        if !slot.is_ready() {
            drop(slot);
            send_error(sender, i18n::player(language, "error.unavailable"));
            return None;
        }
        Some(AuthorizedSender::Player(PlayerContext {
            player,
            key,
            client_locale,
            language,
        }))
    } else {
        let slot = lock(runtime);
        let language = slot.fallback_language();
        if !slot.is_ready() {
            drop(slot);
            send_error(sender, i18n::player(language, "error.unavailable"));
            return None;
        }
        Some(AuthorizedSender::Console { language })
    }
}

async fn require_player(
    runtime: &SharedRuntime,
    sender: &CommandSender,
    permission: &str,
) -> Option<PlayerContext> {
    match authorize_sender(runtime, sender, permission).await? {
        AuthorizedSender::Player(player) => Some(player),
        AuthorizedSender::Console { language } => {
            send_error(
                sender,
                &i18n::diagnostic(language, "command.player_only", &[]),
            );
            None
        }
    }
}

fn resolve_sender_language(slot: &crate::runtime::RuntimeSlot, sender: &CommandSender) -> Language {
    if let Some(player) = sender.as_player() {
        let key = player_key(&player);
        slot.resolve_player_language(key, &player.get_locale())
    } else {
        slot.fallback_language()
    }
}

/// Sends a clean error line via `send_error` (handlers return `Ok(0)` instead of
/// `CommandError::CommandFailed` so Pumpkin does not wrap the message in
/// `Could not parse command:` on Java/Console or a broken syntax error on Bedrock).
fn send_error(sender: &CommandSender, message: &str) {
    sender.send_error(TextComponent::text(message));
}

fn send_mutation_error(sender: &CommandSender, language: Language, error: MutationError) {
    let key = match error {
        MutationError::Unavailable => "error.unavailable",
        MutationError::SaveFailed => "error.state_save",
    };
    send_error(sender, i18n::player(language, key));
}

fn colored(text: &str, color: NamedColor) -> TextComponent {
    TextComponent::text(text).color_named(color)
}

fn prefix_with_spacing(prefix: &str, color: NamedColor) -> TextComponent {
    let component = colored(prefix, color);
    if needs_space_after_prefix(prefix) {
        component.add_child(TextComponent::text(" "))
    } else {
        component
    }
}

fn needs_space_after_prefix(prefix: &str) -> bool {
    !prefix.ends_with('：')
}

fn join_toggle_hint(base: &str, hint: &str) -> String {
    if base.ends_with('。') {
        format!("{base}{hint}")
    } else {
        format!("{base} {hint}")
    }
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
        let Some(ctx) = require_player(&self.runtime, &sender, PERMISSION_TOGGLE).await else {
            return Ok(0);
        };
        let enabled = match lock(&self.runtime).toggle_player(ctx.key) {
            Ok(enabled) => enabled,
            Err(error) => {
                send_mutation_error(&sender, ctx.language, error);
                return Ok(0);
            }
        };

        let base = i18n::player(
            ctx.language,
            if enabled {
                "command.enabled"
            } else {
                "command.disabled"
            },
        );
        let message = if self.show_hint {
            join_toggle_hint(base, i18n::player(ctx.language, "command.empty_hint"))
        } else {
            base.to_owned()
        };

        if enabled {
            refresh_player_verified(&server, ctx.player, &self.runtime).await;
        } else {
            remove_bar_for_player(&self.runtime, ctx.key, ctx.player).await;
        }
        sender.send_message(colored(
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
        let Some(ctx) = require_player(&self.runtime, &sender, PERMISSION_TOGGLE).await else {
            return Ok(0);
        };
        let is_enabled = match lock(&self.runtime).set_player_metric(ctx.key, self.metric) {
            Ok(is_enabled) => is_enabled,
            Err(error) => {
                send_mutation_error(&sender, ctx.language, error);
                return Ok(0);
            }
        };
        let message = i18n::player_fmt(
            ctx.language,
            "command.metric_set",
            &[("metric", self.metric.display_name())],
        );
        if is_enabled {
            refresh_player_verified(&server, ctx.player, &self.runtime).await;
        }
        sender.send_message(colored(&message, NamedColor::Green));
        Ok(1)
    }
}

struct LanguageListHandler {
    runtime: SharedRuntime,
}

impl CommandHandler for LanguageListHandler {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let Some(authorized) = authorize_sender(&self.runtime, &sender, PERMISSION_LANGUAGE).await
        else {
            return Ok(0);
        };

        match authorized {
            AuthorizedSender::Player(ctx) => {
                let (override_lang, fallback_lang) = {
                    let slot = lock(&self.runtime);
                    (
                        slot.player_language_override(ctx.key),
                        slot.fallback_language(),
                    )
                };
                send_player_language_picker(&sender, &ctx, override_lang, fallback_lang);
            }
            AuthorizedSender::Console { language } => {
                sender.send_message(colored(
                    &format!("TPSBar: {}", language.display_label()),
                    NamedColor::Gold,
                ));
                sender.send_message(
                    prefix_with_spacing(
                        i18n::player(language, "language.available_prefix"),
                        NamedColor::Gray,
                    )
                    .add_child(colored(Language::supported_codes_list(), NamedColor::Aqua)),
                );
            }
        }
        Ok(1)
    }
}

fn send_player_language_picker(
    sender: &CommandSender,
    ctx: &PlayerContext,
    override_lang: Option<Language>,
    fallback_lang: Language,
) {
    let status = if let Some(pinned) = override_lang {
        i18n::player_fmt(
            ctx.language,
            "language.current_pinned",
            &[("language", pinned.native_name()), ("code", pinned.bcp47())],
        )
    } else if let Some(detected) = parse_locale(&ctx.client_locale) {
        i18n::player_fmt(
            ctx.language,
            "language.current_auto",
            &[
                ("language", detected.native_name()),
                ("code", detected.bcp47()),
            ],
        )
    } else {
        let trimmed = ctx.client_locale.trim();
        let client = if trimmed.is_empty() { "?" } else { trimmed };
        i18n::player_fmt(
            ctx.language,
            "language.current_fallback",
            &[
                ("client", client),
                ("language", fallback_lang.native_name()),
                ("code", fallback_lang.bcp47()),
            ],
        )
    };
    sender.send_message(colored(&status, NamedColor::Gold));

    let auto_chip = {
        let base = colored(
            "auto",
            if override_lang.is_none() {
                NamedColor::Green
            } else {
                NamedColor::Aqua
            },
        )
        .click_run_command("/tpsbar language auto")
        .hover_show_text(colored(
            i18n::player(ctx.language, "language.auto_tooltip"),
            NamedColor::Gray,
        ));
        if override_lang.is_none() {
            base.bold(true)
        } else {
            base
        }
    };
    sender.send_message(
        prefix_with_spacing(
            i18n::player(ctx.language, "language.available_prefix"),
            NamedColor::Gray,
        )
        .add_child(auto_chip),
    );

    for chunk in Language::ALL.chunks(LANGUAGES_PER_LINE) {
        let mut row = TextComponent::text("  ");
        for (index, &candidate) in chunk.iter().enumerate() {
            if index > 0 {
                row = row.add_child(colored(" · ", NamedColor::DarkGray));
            }
            let is_active = candidate == ctx.language;
            let is_pinned = override_lang == Some(candidate);
            let label = candidate.display_label();
            let command = format!("/tpsbar language {}", candidate.bcp47());
            let hover = format!("{} — {command}", candidate.english_name());
            let entry = colored(
                &label,
                if is_active {
                    NamedColor::Green
                } else {
                    NamedColor::Aqua
                },
            )
            .click_run_command(&command)
            .hover_show_text(colored(&hover, NamedColor::Gray));
            let entry = if is_pinned { entry.bold(true) } else { entry };
            row = row.add_child(entry);
        }
        sender.send_message(row);
    }
}

struct SetLanguageHandler {
    runtime: SharedRuntime,
}

impl CommandHandler for SetLanguageHandler {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let Some(ctx) = require_player(&self.runtime, &sender, PERMISSION_LANGUAGE).await else {
            return Ok(0);
        };
        let (Arg::Simple(raw_input) | Arg::Msg(raw_input)) = args.get_value(LANGUAGE_ARG) else {
            send_error(&sender, i18n::player(ctx.language, "error.unavailable"));
            return Ok(0);
        };
        let trimmed = raw_input.trim();

        if trimmed.eq_ignore_ascii_case("auto") {
            if let Err(error) = lock(&self.runtime).set_player_language(ctx.key, None) {
                send_mutation_error(&sender, ctx.language, error);
                return Ok(0);
            }
            let next_lang =
                lock(&self.runtime).resolve_player_language(ctx.key, &ctx.client_locale);
            let message = i18n::player_fmt(
                next_lang,
                "language.reset_auto",
                &[
                    ("language", next_lang.native_name()),
                    ("code", next_lang.bcp47()),
                ],
            );
            sender.send_message(colored(&message, NamedColor::Green));
            return Ok(1);
        }

        let Some(target_lang) = parse_locale(trimmed) else {
            let message = i18n::player_fmt(ctx.language, "language.unknown", &[("input", trimmed)]);
            send_error(&sender, &message);
            return Ok(0);
        };

        if let Err(error) = lock(&self.runtime).set_player_language(ctx.key, Some(target_lang)) {
            send_mutation_error(&sender, ctx.language, error);
            return Ok(0);
        }
        let message = i18n::player_fmt(
            target_lang,
            "language.set",
            &[
                ("language", target_lang.native_name()),
                ("code", target_lang.bcp47()),
            ],
        );
        sender.send_message(colored(&message, NamedColor::Green));
        Ok(1)
    }
}

struct LanguageSuggestionHandler {
    runtime: SharedRuntime,
}

impl CommandSuggestionHandler for LanguageSuggestionHandler {
    async fn suggest(
        &self,
        sender: CommandSender,
        _server: Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let empty = || CommandSuggestions {
            start: request.start,
            length: 0,
            values: Vec::new(),
        };
        let ready = lock(&self.runtime).is_ready();
        if !ready || !sender.has_permission(PERMISSION_LANGUAGE.to_string()).await {
            return empty();
        }
        let language = {
            let slot = lock(&self.runtime);
            if !slot.is_ready() {
                return empty();
            }
            resolve_sender_language(&slot, &sender)
        };

        let query = request.remaining.trim();
        let mut values = Vec::with_capacity(Language::COUNT + 1);
        if matches_auto_filter(query) {
            values.push(CommandSuggestion {
                value: "auto".to_string(),
                tooltip: Some(TextComponent::text(i18n::player(
                    language,
                    "language.auto_tooltip",
                ))),
            });
        }
        for candidate in Language::ALL {
            if candidate.matches_suggestion_filter(query) {
                values.push(CommandSuggestion {
                    value: candidate.bcp47().to_string(),
                    tooltip: Some(TextComponent::text(&candidate.display_label())),
                });
            }
        }
        let length = u32::try_from(request.remaining.len()).unwrap_or(u32::MAX);
        CommandSuggestions {
            start: request.start,
            length,
            values,
        }
    }
}

fn matches_auto_filter(query: &str) -> bool {
    let query = query.trim();
    query.is_empty()
        || "auto"
            .as_bytes()
            .get(..query.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(query.as_bytes()))
}

struct HelpHandler {
    runtime: SharedRuntime,
}

impl CommandHandler for HelpHandler {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let Some(authorized) = authorize_sender(&self.runtime, &sender, PERMISSION_HELP).await
        else {
            return Ok(0);
        };
        let language = match authorized {
            AuthorizedSender::Player(ctx) => ctx.language,
            AuthorizedSender::Console { language } => language,
        };

        let can_toggle = sender.has_permission(PERMISSION_TOGGLE.to_string()).await;
        let can_language = sender.has_permission(PERMISSION_LANGUAGE.to_string()).await;
        let can_info = sender.has_permission(PERMISSION_INFO.to_string()).await;

        sender.send_message(colored(
            i18n::player(language, "help.header"),
            NamedColor::Gold,
        ));
        if can_toggle {
            sender.send_message(help_entry(
                "/tpsbar",
                "/tpsbar",
                i18n::player(language, "help.toggle"),
            ));
            sender.send_message(help_entry(
                "/tpsbar by mspt|tps|ping",
                "/tpsbar by ",
                i18n::player(language, "help.by"),
            ));
        }
        if can_language {
            sender.send_message(help_entry(
                "/tpsbar language [code|auto]",
                "/tpsbar language ",
                i18n::player(language, "help.language"),
            ));
        }
        sender.send_message(help_entry(
            "/tpsbar help",
            "/tpsbar help",
            i18n::player(language, "help.help"),
        ));
        if can_info {
            sender.send_message(help_entry(
                "/tpsbar info",
                "/tpsbar info",
                i18n::player(language, "help.info"),
            ));
        }

        if can_toggle {
            let legend = prefix_with_spacing(
                i18n::player(language, "help.legend_prefix"),
                NamedColor::Gray,
            )
            .add_child(colored(
                i18n::player(language, "help.legend_green"),
                NamedColor::Green,
            ))
            .add_child(colored(" · ", NamedColor::DarkGray))
            .add_child(colored(
                i18n::player(language, "help.legend_yellow"),
                NamedColor::Yellow,
            ))
            .add_child(colored(" · ", NamedColor::DarkGray))
            .add_child(colored(
                i18n::player(language, "help.legend_gold"),
                NamedColor::Gold,
            ))
            .add_child(colored(" · ", NamedColor::DarkGray))
            .add_child(colored(
                i18n::player(language, "help.legend_red"),
                NamedColor::Red,
            ))
            .add_child(colored(" — ", NamedColor::DarkGray))
            .add_child(colored(
                i18n::player(language, "help.legend_suffix"),
                NamedColor::Gray,
            ));
            sender.send_message(legend);
        } else {
            sender.send_message(colored(
                i18n::player(language, "help.admin_only_note"),
                NamedColor::DarkGray,
            ));
        }
        Ok(1)
    }
}

fn help_entry(syntax: &str, suggest: &str, description: &str) -> TextComponent {
    TextComponent::text("  ")
        .add_child(colored(syntax, NamedColor::Aqua).click_suggest_command(suggest))
        .add_child(colored(" - ", NamedColor::DarkGray))
        .add_child(colored(description, NamedColor::White))
}

struct InfoHandler {
    runtime: SharedRuntime,
}

impl CommandHandler for InfoHandler {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let Some(authorized) = authorize_sender(&self.runtime, &sender, PERMISSION_INFO).await
        else {
            return Ok(0);
        };
        match authorized {
            AuthorizedSender::Player(ctx) => {
                match info::start_for_player(&self.runtime, ctx.key, &ctx.player, ctx.language) {
                    info::StartInfoResult::Started => Ok(1),
                    info::StartInfoResult::AlreadyPlaying => {
                        sender.send_message(colored(
                            i18n::player(ctx.language, "info.already_playing"),
                            NamedColor::Gray,
                        ));
                        Ok(0)
                    }
                    info::StartInfoResult::Unavailable => {
                        send_error(&sender, i18n::player(ctx.language, "error.unavailable"));
                        Ok(0)
                    }
                }
            }
            AuthorizedSender::Console { language } => {
                info::send_immediately(&sender, language);
                Ok(1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{join_toggle_hint, matches_auto_filter, needs_space_after_prefix};

    #[test]
    fn auto_filter_matches_case_insensitive_prefixes_only() {
        assert!(matches_auto_filter(""));
        assert!(matches_auto_filter("a"));
        assert!(matches_auto_filter("AU"));
        assert!(matches_auto_filter("auto"));
        assert!(!matches_auto_filter("automatic"));
        assert!(!matches_auto_filter("zh"));
    }

    #[test]
    fn cjk_fullwidth_join_points_skip_redundant_ascii_space() {
        assert_eq!(
            join_toggle_hint("TPSBar 已开启。", "提示：直接输入 /tpsbar。"),
            "TPSBar 已开启。提示：直接输入 /tpsbar。"
        );
        assert_eq!(
            join_toggle_hint("TPSBar enabled.", "Tip: /tpsbar works too."),
            "TPSBar enabled. Tip: /tpsbar works too."
        );
        assert_eq!(
            join_toggle_hint("TPSBar चालू है।", "सुझाव: /tpsbar।"),
            "TPSBar चालू है। सुझाव: /tpsbar।"
        );
        assert!(!needs_space_after_prefix("可用语言："));
        assert!(!needs_space_after_prefix("颜色看 MSPT："));
        assert!(needs_space_after_prefix("Available languages:"));
        assert!(needs_space_after_prefix("Bar color follows MSPT:"));
    }

    #[test]
    fn join_spacing_invariants_hold_across_all_20_languages() {
        use crate::i18n::{self, Language};

        for language in Language::ALL {
            let enabled = i18n::player(language, "command.enabled");
            let disabled = i18n::player(language, "command.disabled");
            let hint = i18n::player(language, "command.empty_hint");
            let is_fullwidth_stop =
                matches!(language, Language::ZhHans | Language::ZhHant | Language::Ja);
            for base in [enabled, disabled] {
                let joined = join_toggle_hint(base, hint);
                if is_fullwidth_stop {
                    assert_eq!(joined, format!("{base}{hint}"), "{}", language.bcp47());
                } else {
                    assert_eq!(joined, format!("{base} {hint}"), "{}", language.bcp47());
                }
            }

            let avail = i18n::player(language, "language.available_prefix");
            let legend = i18n::player(language, "help.legend_prefix");
            let is_fullwidth_colon = matches!(language, Language::ZhHans | Language::ZhHant);
            assert_eq!(
                !needs_space_after_prefix(avail),
                is_fullwidth_colon,
                "available_prefix {}",
                language.bcp47()
            );
            assert_eq!(
                !needs_space_after_prefix(legend),
                is_fullwidth_colon,
                "legend_prefix {}",
                language.bcp47()
            );
        }
    }
}
