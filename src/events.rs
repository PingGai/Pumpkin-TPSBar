//! Player lifecycle event handlers for `BossBar` attachment, cleanup, and reattachment.

use pumpkin_plugin_api::{
    Server,
    events::{
        EventHandler, EventRef, PlayerChangeWorldEvent, PlayerJoinEvent, PlayerLeaveEvent,
        PlayerRespawnEvent,
    },
};

use crate::runtime::{
    SharedRuntime, handle_player_leave, join_player, player_entity_id, player_key,
    schedule_reattach,
};

pub struct JoinHandler {
    pub runtime: SharedRuntime,
}

impl EventHandler<PlayerJoinEvent> for JoinHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerJoinEvent>) {
        let Ok(event) = event.get() else {
            return;
        };
        // Cancelling PlayerJoinEvent in Pumpkin only suppresses the join message; the player still joins.
        join_player(&server, event.player, &self.runtime).await;
    }
}

pub struct LeaveHandler {
    pub runtime: SharedRuntime,
}

impl EventHandler<PlayerLeaveEvent> for LeaveHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        let Ok(event) = event.get() else {
            return;
        };
        handle_player_leave(&self.runtime, event.player).await;
    }
}

pub struct RespawnHandler {
    pub runtime: SharedRuntime,
}

impl EventHandler<PlayerRespawnEvent> for RespawnHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerRespawnEvent>) {
        let Ok(event) = event.get() else {
            return;
        };
        let key = player_key(&event.player);
        let entity_id = player_entity_id(&event.player);
        schedule_reattach(&self.runtime, key, entity_id);
    }
}

pub struct ChangeWorldHandler {
    pub runtime: SharedRuntime,
}

impl EventHandler<PlayerChangeWorldEvent> for ChangeWorldHandler {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerChangeWorldEvent>) {
        let Ok(event) = event.get() else {
            return;
        };
        if event.cancelled {
            return;
        }
        let key = player_key(&event.player);
        let entity_id = player_entity_id(&event.player);
        schedule_reattach(&self.runtime, key, entity_id);
    }
}
