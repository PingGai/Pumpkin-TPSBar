//! `TPSBar` plugin entry point: metadata, permission tree, command registration,
//! event wiring, and scheduler lifecycle.

mod commands;
mod config;
mod display;
mod events;
mod i18n;
mod metrics;
mod runtime;
mod state;
mod storage;

use std::{mem, path::PathBuf, sync::Mutex};

use pumpkin_plugin_api::{
    Context, Plugin, PluginMetadata,
    events::{EventPriority, unregister_event_handler},
    permission::{Permission, PermissionChild, PermissionDefault, PermissionLevel},
    permissions, scheduler,
};

use crate::{
    config::load_or_create,
    events::{ChangeWorldHandler, JoinHandler, LeaveHandler, RespawnHandler},
    i18n::{Language, diagnostic},
    runtime::{
        PERMISSION_ALL, PERMISSION_HELP, PERMISSION_INFO, PERMISSION_LANGUAGE, PERMISSION_TOGGLE,
        PERMISSION_USE, SharedRuntime, lock, lock_unpoisoned, new_shared_runtime, refresh_all,
        shutdown,
    },
    state::StateStore,
};

const BUILD_VERSION: &str = match option_env!("TPSBAR_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

struct TpsBarPlugin {
    runtime: SharedRuntime,
    refresh_task_id: Mutex<Option<u32>>,
    event_handler_ids: Mutex<Vec<u32>>,
}

impl Plugin for TpsBarPlugin {
    fn new() -> Self {
        Self {
            runtime: new_shared_runtime(),
            refresh_task_id: Mutex::new(None),
            event_handler_ids: Mutex::new(Vec::new()),
        }
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: env!("CARGO_PKG_NAME").to_string(),
            version: BUILD_VERSION.to_string(),
            authors: vec!["PING".to_string()],
            description: env!("CARGO_PKG_DESCRIPTION").to_string(),
            dependencies: vec![],
            permissions: vec![
                permissions::FS_READ_DATA.to_string(),
                permissions::FS_WRITE_DATA.to_string(),
            ],
        }
    }

    async fn on_load(&self, context: Context) -> pumpkin_plugin_api::Result<()> {
        i18n::ensure_loaded(Language::En)?;

        let data_folder = PathBuf::from(context.get_data_folder());
        let loaded_config = load_or_create(&data_folder)?;
        let fallback_language = loaded_config.config.fallback_language();
        i18n::ensure_loaded(fallback_language)?;

        if let Some(warning) = &loaded_config.warning {
            tracing::warn!("{warning}");
        }
        tracing::info!(
            path = %loaded_config.path.display(),
            "{}",
            diagnostic(fallback_language, "config.loaded", &[])
        );

        let state_store = StateStore::new(&data_folder).with_language(fallback_language);
        let loaded_state = state_store.load()?;
        if let Some(warning) = &loaded_state.warning {
            tracing::warn!("{warning}");
        }
        let needs_recovery_flush = loaded_state.warning.is_some();

        let refresh_interval_ticks = loaded_config.config.refresh_interval_ticks;
        let op_level = permission_level(loaded_config.config.permission.default_op_level);
        register_permissions(&context, fallback_language, op_level)?;

        lock(&self.runtime).activate(
            loaded_config.config,
            loaded_state.state,
            state_store,
            needs_recovery_flush,
        );

        context
            .register_command(
                commands::build(self.runtime.clone()),
                PERMISSION_USE.to_string(),
            )
            .await;

        *lock_unpoisoned(&self.event_handler_ids) =
            register_event_handlers(&context, &self.runtime);

        let runtime = self.runtime.clone();
        let refresh_task_id =
            scheduler::schedule_repeating_task(1, refresh_interval_ticks, move |server| {
                let runtime = runtime.clone();
                async move {
                    refresh_all(&server, &runtime).await;
                }
            });
        *lock_unpoisoned(&self.refresh_task_id) = Some(refresh_task_id);

        tracing::info!(
            version = BUILD_VERSION,
            refresh_interval_ticks,
            root_permission = PERMISSION_USE,
            toggle_permission = PERMISSION_TOGGLE,
            "{}",
            diagnostic(fallback_language, "plugin.loaded", &[])
        );
        Ok(())
    }

    async fn on_unload(&self, _context: Context) -> pumpkin_plugin_api::Result<()> {
        if let Some(task_id) = lock_unpoisoned(&self.refresh_task_id).take() {
            scheduler::cancel_task(task_id);
        }
        let handler_ids = mem::take(&mut *lock_unpoisoned(&self.event_handler_ids));
        for handler_id in handler_ids {
            let _ = unregister_event_handler(handler_id);
        }

        let (was_running, fallback_language, result) = shutdown(&self.runtime).await;
        if was_running {
            tracing::info!("{}", diagnostic(fallback_language, "plugin.unloaded", &[]));
        }
        result
    }
}

fn register_permissions(
    context: &Context,
    language: Language,
    op_level: PermissionLevel,
) -> pumpkin_plugin_api::Result<()> {
    let leaves = [
        (PERMISSION_USE, "permission.use", PermissionDefault::Allow),
        (PERMISSION_INFO, "permission.info", PermissionDefault::Allow),
        (PERMISSION_HELP, "permission.help", PermissionDefault::Allow),
        (
            PERMISSION_LANGUAGE,
            "permission.language",
            PermissionDefault::Allow,
        ),
        (
            PERMISSION_TOGGLE,
            "permission.toggle",
            PermissionDefault::Op(op_level),
        ),
    ];
    let children = leaves
        .iter()
        .map(|(node, _, _)| PermissionChild {
            node: (*node).to_string(),
            value: true,
        })
        .collect();
    for (node, desc_key, default) in leaves {
        context.register_permission(&Permission {
            node: node.to_string(),
            description: diagnostic(language, desc_key, &[]),
            default,
            children: vec![],
        })?;
    }
    context.register_permission(&Permission {
        node: PERMISSION_ALL.to_string(),
        description: diagnostic(language, "permission.all", &[]),
        default: PermissionDefault::Op(op_level),
        children,
    })
}

fn register_event_handlers(context: &Context, runtime: &SharedRuntime) -> Vec<u32> {
    vec![
        context.register_event_handler(
            JoinHandler {
                runtime: runtime.clone(),
            },
            EventPriority::Normal,
            false,
        ),
        context.register_event_handler(
            LeaveHandler {
                runtime: runtime.clone(),
            },
            EventPriority::Normal,
            false,
        ),
        context.register_event_handler(
            RespawnHandler {
                runtime: runtime.clone(),
            },
            EventPriority::Lowest,
            false,
        ),
        context.register_event_handler(
            ChangeWorldHandler {
                runtime: runtime.clone(),
            },
            EventPriority::Lowest,
            false,
        ),
    ]
}

const fn permission_level(level: u8) -> PermissionLevel {
    match level {
        0 => PermissionLevel::Zero,
        1 => PermissionLevel::One,
        2 => PermissionLevel::Two,
        3 => PermissionLevel::Three,
        _ => PermissionLevel::Four,
    }
}

pumpkin_plugin_api::register_plugin!(TpsBarPlugin);
