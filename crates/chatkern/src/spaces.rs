//! Spaces fassen Räume zusammen (#215, Schritt 7). Welche Räume dazugehören,
//! steht in den Zustandsdaten des Space; der Homeserver sieht sie.

use std::collections::{BTreeMap, BTreeSet};

use matrix_sdk::RoomState;
use matrix_sdk::deserialized_responses::SyncOrStrippedState;
use matrix_sdk::ruma::events::space::child::SpaceChildEventContent;
use matrix_sdk::ruma::events::{StateEventType, SyncStateEvent};
use matrix_sdk::ruma::room::RoomType;
use matrix_sdk::ruma::{OwnedRoomId, RoomId};
use matrix_sdk_ui::spaces::room_list::SpaceRoomListPaginationState as Page;
use matrix_sdk_ui::spaces::{SpaceRoomList, SpaceService};
use serde::Serialize;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use crate::rooms::joined;
use crate::{Chat, Error, Result, text};

/// Seiten, die [`children`] höchstens vom Server holt.
const MAX_PAGES: usize = 10;

/// Ein Space, in dem ich Mitglied bin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    /// 0: ganz oben, 1: in einem anderen Space, …
    pub depth: usize,
    /// Direkt enthaltene Räume und Spaces.
    pub children: Vec<String>,
    /// Alles darin, auch über enthaltene Spaces.
    pub rooms: Vec<String>,
    /// Ich darf Räume aufnehmen und entfernen.
    pub edit: bool,
}

/// Raum oder Space in einem Space. Alle Angaben sind fremd.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Child {
    pub id: String,
    /// Link zum Beitreten; er nennt Server, die den Raum kennen.
    pub address: String,
    pub name: String,
    pub topic: String,
    pub members: u64,
    pub joined: bool,
    pub space: bool,
}

type Tree = BTreeMap<OwnedRoomId, Vec<OwnedRoomId>>;

/// Meldet die Spaces sofort und nach jeder Änderung, bis der Tresor sperrt.
pub async fn watch(chat: &Chat, on: impl Fn(&[Space])) {
    let Ok(client) = chat.client() else { return };
    let mut updates = client.subscribe_to_all_room_updates();
    let mut shown = None;
    loop {
        let l = list(chat).await;
        if chat.check().is_err() {
            return;
        }
        if shown.as_ref() != Some(&l) {
            on(&l);
            shown = Some(l);
        }
        if let Err(RecvError::Closed) = updates.recv().await {
            return;
        }
        // Mehrere Abgleiche kurz hintereinander zählen einmal.
        tokio::time::sleep(crate::rooms::GATHER).await;
        while !matches!(
            updates.try_recv(),
            Err(TryRecvError::Empty | TryRecvError::Closed)
        ) {}
    }
}

async fn list(chat: &Chat) -> Vec<Space> {
    let Ok(client) = chat.client() else {
        return Vec::new();
    };
    let mut tree = Tree::new();
    let mut known = BTreeMap::new();
    for room in client.joined_space_rooms() {
        let id = room.room_id().to_owned();
        tree.insert(id.clone(), direct(&room).await);
        let me = room.own_user_id();
        let power = room.power_levels_or_default().await;
        let name = room
            .cached_display_name()
            .map(|n| text::name(&n.to_string()));
        known.insert(
            id,
            Space {
                id: room.room_id().to_string(),
                name: name
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Space ohne Namen".into()),
                avatar: room.avatar_url().map(|u| u.to_string()),
                depth: 0,
                children: Vec::new(),
                rooms: Vec::new(),
                edit: power.user_can_send_state(me, StateEventType::SpaceChild),
            },
        );
    }
    let name = |id: &OwnedRoomId| known.get(id).map(|s| s.name.to_lowercase());
    order(&tree, name)
        .into_iter()
        .filter_map(|(id, depth)| {
            let s = known.get(&id)?.clone();
            let ids =
                |l: &mut dyn Iterator<Item = &OwnedRoomId>| l.map(|r| r.to_string()).collect();
            Some(Space {
                depth,
                children: ids(&mut tree.get(&id)?.iter()),
                rooms: ids(&mut inside(&tree, &id).iter()),
                ..s
            })
        })
        .collect()
}

/// Direkt enthaltene Räume in der Reihenfolge, die der Space vorgibt.
async fn direct(space: &matrix_sdk::Room) -> Vec<OwnedRoomId> {
    let events = space.get_state_events_static::<SpaceChildEventContent>();
    let mut l: Vec<_> = events
        .await
        .unwrap_or_default()
        .iter()
        .filter_map(|e| match e.deserialize() {
            // Ohne Server (`via`) ist der Eintrag entfernt.
            Ok(SyncOrStrippedState::Sync(SyncStateEvent::Original(e)))
                if !e.content.via.is_empty() =>
            {
                let order = e.content.order.map(|o| o.to_string());
                Some((order.is_none(), order, e.origin_server_ts, e.state_key))
            }
            _ => None,
        })
        .collect();
    l.sort();
    l.into_iter().map(|(.., id)| id).collect()
}

/// Alles unterhalb von `id`, ohne `id` selbst. Spaces können sich im Kreis
/// enthalten.
fn inside(tree: &Tree, id: &OwnedRoomId) -> BTreeSet<OwnedRoomId> {
    let mut found = BTreeSet::new();
    let mut open = vec![id];
    while let Some(id) = open.pop() {
        for c in tree.get(id).into_iter().flatten() {
            if found.insert(c.clone()) {
                open.push(c);
            }
        }
    }
    found.remove(id);
    found
}

/// Spaces von oben nach unten mit ihrer Tiefe, jeder einmal.
fn order(tree: &Tree, name: impl Fn(&OwnedRoomId) -> Option<String>) -> Vec<(OwnedRoomId, usize)> {
    let nested: BTreeSet<_> = tree
        .iter()
        .flat_map(|(p, l)| l.iter().filter(move |c| *c != p))
        .collect();
    let mut ids: Vec<_> = tree.keys().collect();
    // Enthält ein Kreis alle Spaces, beginnt er beim ersten Namen.
    ids.sort_by_key(|id| (nested.contains(id), name(id)));
    let mut out: Vec<(OwnedRoomId, usize)> = Vec::new();
    let mut seen = BTreeSet::new();
    for id in ids {
        let mut open = vec![(id, 0)];
        while let Some((id, depth)) = open.pop() {
            let Some(l) = tree.get(id) else { continue };
            if seen.insert(id) {
                out.push((id.clone(), depth));
                open.extend(l.iter().rev().map(|c| (c, depth + 1)));
            }
        }
    }
    out
}

/// Räume eines Space, auch solche, in denen ich nicht bin.
pub async fn children(chat: &Chat, space: &str) -> Result<Vec<Child>> {
    let room = joined(chat, space)?;
    let id = room.room_id().to_owned();
    let list = SpaceRoomList::new(chat.client()?.clone(), id).await;
    for _ in 0..MAX_PAGES {
        let load: crate::Boxed<'_, _> = Box::pin(list.paginate());
        load.await.map_err(|_| Error::Connect)?;
        if let Page::Idle { end_reached: true } = list.pagination_state() {
            break;
        }
    }
    chat.check()?;
    let rooms = list.rooms().await.into_iter();
    Ok(rooms
        .map(|r| {
            let name = text::name(&r.display_name);
            Child {
                address: r.room_id.matrix_to_uri_via(r.via).to_string(),
                name: match name.is_empty() {
                    true => r.room_id.to_string(),
                    false => name,
                },
                topic: crate::manage::topic(r.topic.as_deref().unwrap_or_default()),
                members: r.num_joined_members,
                joined: r.state == Some(RoomState::Joined),
                space: r.room_type == Some(RoomType::Space),
                id: r.room_id.to_string(),
            }
        })
        .collect())
}

/// Nimmt einen Raum in einen Space auf oder heraus. Mitglieder ändern sich
/// dadurch nicht.
pub async fn put(chat: &Chat, space: &str, room: &str, on: bool) -> Result<()> {
    let space = joined(chat, space)?.room_id().to_owned();
    let room = RoomId::parse(room).map_err(|_| Error::NoRoom)?;
    if space == room {
        return Err(Error::Manage);
    }
    let client = chat.client()?.clone();
    let change: crate::Boxed<'_, _> = Box::pin(async {
        let s = SpaceService::new(client).await;
        match on {
            true => s.add_child_to_space(room, space).await,
            false => s.remove_child_from_space(room, space).await,
        }
    });
    chat.bound(change).await?.map_err(|_| Error::Manage)?;
    chat.check()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(l: &[(&str, &[&str])]) -> Tree {
        let id = |s: &str| RoomId::parse(format!("!{s}:example.org")).unwrap();
        let all = |l: &[&str]| l.iter().map(|s| id(s)).collect();
        l.iter().map(|(s, c)| (id(s), all(c))).collect()
    }
    fn short(id: &OwnedRoomId) -> String {
        id.as_str()[1..id.as_str().find(':').unwrap()].to_owned()
    }

    #[test]
    fn spaces_stehen_unter_ihrem_space() {
        let t = tree(&[("b", &["c", "r1"]), ("a", &["r2"]), ("c", &["r3"])]);
        let l = order(&t, |id| Some(short(id)));
        let l: Vec<_> = l.iter().map(|(id, d)| (short(id), *d)).collect();
        assert_eq!(l, [("a".into(), 0), ("b".into(), 0), ("c".into(), 1)]);
        let b = t.keys().find(|k| short(k) == "b").unwrap();
        let all: Vec<_> = inside(&t, b).iter().map(short).collect();
        assert_eq!(all, ["c", "r1", "r3"]);
    }

    #[test]
    fn kreise_enden() {
        let t = tree(&[("a", &["b"]), ("b", &["a", "b", "r"])]);
        let l = order(&t, |id| Some(short(id)));
        assert_eq!(l.len(), 2);
        let a = t.keys().next().unwrap();
        let all: Vec<_> = inside(&t, a).iter().map(short).collect();
        assert_eq!(all, ["b", "r"]);
    }
}
