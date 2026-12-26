use pumpkin_plugin_api::{
    Server,
    events::{
        EventHandler, EventRef, PlayerChangeWorldEvent, PlayerJoinEvent, PlayerLeaveEvent,
        PlayerRespawnEvent,
    },
};

use crate::runtime::{
    SharedRuntime, join_player, player_entity_id, player_key, remove_bar_if_entity_matches,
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
        // Pumpkin 中取消 PlayerJoinEvent 仅隐藏进服广播，玩家仍正常进入服务端。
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
        let key = player_key(&event.player);
        let entity_id = player_entity_id(&event.player);
        remove_bar_if_entity_matches(&self.runtime, key, event.player, entity_id).await;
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
