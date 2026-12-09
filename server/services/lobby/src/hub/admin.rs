//! The management API's side of the hub (ADMIN_API.md §4.2, §4.3, §4.9; OD-254 M2): who holds
//! what, the operator's kick, and the drain's end of every lobby.

use super::Hub;
use serde_json::json;

impl Hub {
    /// The lobby `key` holds a seat in, if any.
    pub fn seat_lobby(&self, key: &str) -> Option<String> {
        self.seat_of.get(key).cloned()
    }

    /// The operator's kick (§4.3): ends `key`'s game session in memory and its lobby seat (the
    /// lobby's members see it leave; its roster shows `ended.reason: "kicked"`). Presences and a
    /// hosted lobby stay. Answers whether there was anything to end.
    pub fn admin_kick(&mut self, key: &str, now: i64) -> bool {
        let session = self.end_seat_of(key);
        let lobby = self.seat_of.get(key).cloned();
        if let Some(id) = &lobby {
            self.push(key, "kicked", json!({ "lobbyId": id }), now);
            self.leave_seat(key, "kicked", "kicked", now);
            self.ended_by_operator.insert(key.to_owned());
        }
        if session || lobby.is_some() {
            self.bump();
        }
        session || lobby.is_some()
    }

    /// The drain (SERVER.md §8): every lobby ends (its members' rosters show `lobby_ended`).
    pub fn end_all_lobbies(&mut self, now: i64) {
        let ids: Vec<String> = self.lobbies.keys().cloned().collect();
        for id in ids {
            self.end_lobby(&id, "server_stopping", now);
        }
    }
}
