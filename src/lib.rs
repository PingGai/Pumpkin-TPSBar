mod commands;
mod config;
mod display;
mod events;
mod i18n;
mod metrics;
mod runtime;
mod state;

use std::{mem, path::PathBuf, sync::Mutex};

use pumpkin_plugin_api::{
    Context, Plugin, PluginMetadata,
    events::{EventPriority, unregister_event_handler},
    permission::{Permission, PermissionDefault, PermissionLevel},
    permissions, scheduler,
};

use crate::{
    config::load_or_create,
    events::{ChangeWorldHandler, JoinHandler, LeaveHandler, RespawnHandler},
    i18n::{Localizer, diagnostic},
    runtime::{
        PERMISSION_NODE, RuntimeState, SharedRuntime, lock, new_shared_runtime, refresh_all,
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
            description: diagnostic("zh_cn", "plugin.description", &[]),
            dependencies: vec![],
            permissions: vec![
                permissions::FS_READ_DATA.to_string(),
                permissions::FS_WRITE_DATA.to_string(),
            ],
        }
    }

    async fn on_load(&self, context: Context) -> pumpkin_plugin_api::Result<()> {
        let data_folder = PathBuf::from(context.get_data_folder());
        let loaded_config = load_or_create(&data_folder)?;
        if let Some(warning) = &loaded_config.warning {
            tracing::warn!(%warning);
        }
        tracing::info!(
            path = %loaded_config.path.display(),
            "{}",
            diagnostic(&loaded_config.config.fallback_locale, "config.loaded", &[])
        );

        let localizer = Localizer::load()?;
        let state_store =
            StateStore::new(&data_folder).with_locale(&loaded_config.config.fallback_locale);
        let loaded_state = state_store.load()?;
        if let Some(warning) = &loaded_state.warning {
            tracing::warn!(%warning);
        }
        let state_dirty = loaded_state.warning.is_some();

        let refresh_interval_ticks = loaded_config.config.refresh_interval_ticks;
        let permission_level = permission_level(loaded_config.config.permission.default_op_level);
        let permission_description = localizer.message(
            &loaded_config.config.fallback_locale,
            &loaded_config.config.fallback_locale,
            "diagnostic.permission.description",
            &[],
        );
        context.register_permission(&Permission {
            node: PERMISSION_NODE.to_string(),
            description: permission_description,
            default: PermissionDefault::Op(permission_level),
            children: vec![],
        })?;

        *lock(&self.runtime) = RuntimeState::initialized(
            loaded_config.config,
            localizer,
            loaded_state.state,
            state_store,
            state_dirty,
        );

        context
            .register_command(
                commands::build(self.runtime.clone()),
                PERMISSION_NODE.to_string(),
            )
            .await;

        *self
            .event_handler_ids
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            register_event_handlers(&context, &self.runtime);

        let runtime = self.runtime.clone();
        let refresh_task_id =
            scheduler::schedule_repeating_task(1, refresh_interval_ticks, move |server| {
                let runtime = runtime.clone();
                async move {
                    refresh_all(&server, &runtime).await;
                }
            });
        *self
            .refresh_task_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(refresh_task_id);

        let fallback_locale = lock(&self.runtime).config.fallback_locale.clone();
        tracing::info!(
            version = BUILD_VERSION,
            refresh_interval_ticks,
            permission = PERMISSION_NODE,
            "{}",
            diagnostic(&fallback_locale, "plugin.loaded", &[])
        );
        Ok(())
    }

    async fn on_unload(&self, _context: Context) -> pumpkin_plugin_api::Result<()> {
        let task_id = self
            .refresh_task_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task_id) = task_id {
            scheduler::cancel_task(task_id);
        }
        let handler_ids = mem::take(
            &mut *self
                .event_handler_ids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for handler_id in handler_ids {
            let _ = unregister_event_handler(handler_id);
        }

        let (was_initialized, fallback_locale) = {
            let state = lock(&self.runtime);
            (state.is_initialized(), state.config.fallback_locale.clone())
        };
        let result = shutdown(&self.runtime).await;
        if was_initialized {
            tracing::info!("{}", diagnostic(&fallback_locale, "plugin.unloaded", &[]));
        }
        result
    }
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
