use pumpkin_plugin_api::{
    Server,
    events::{EventHandler, EventRef, PlayerJoinEvent, PlayerLeaveEvent},
};

use crate::runtime::{SharedRuntime, player_key, refresh_player, remove_bar};

pub struct JoinHandler {
    pub runtime: SharedRuntime,
}

impl EventHandler<PlayerJoinEvent> for JoinHandler {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerJoinEvent>) {
        let Ok(event) = event.get() else {
            return;
        };
        let key = player_key(&event.player);
        remove_bar(&self.runtime, key).await;
        refresh_player(&server, event.player, &self.runtime).await;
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
        remove_bar(&self.runtime, player_key(&event.player)).await;
    }
}
