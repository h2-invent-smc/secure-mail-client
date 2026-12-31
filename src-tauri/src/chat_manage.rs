//! Räume anlegen, finden und verwalten (#215, Schritt 7). Ob etwas erlaubt
//! ist, prüft der Homeserver.

use std::sync::Arc;

use chatkern::manage::{self, Details, Found, Mode, New, Role};
use chatkern::rooms;
use chatkern::spaces::{self, Child};
use tauri::State;

use crate::chat::msg;
use crate::chat_rooms::chat;
use crate::{AppState, CmdResult};

/// Legt einen Raum an und nennt seine Kennung.
#[tauri::command]
pub async fn chat_create(state: State<'_, Arc<AppState>>, new: New) -> CmdResult<String> {
    let c = chat(&state)?;
    manage::create(&c, &new).await.map_err(msg)
}

/// Tritt einem Raum bei und nennt seine Kennung.
#[tauri::command]
pub async fn chat_join(state: State<'_, Arc<AppState>>, address: String) -> CmdResult<String> {
    let c = chat(&state)?;
    manage::join(&c, &address).await.map_err(msg)
}

/// Sucht im Verzeichnis öffentlicher Räume.
#[tauri::command]
pub async fn chat_public(
    state: State<'_, Arc<AppState>>,
    query: String,
    server: String,
) -> CmdResult<Vec<Found>> {
    let c = chat(&state)?;
    manage::find_public(&c, &query, &server).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_details(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<Details> {
    let c = chat(&state)?;
    manage::details(&c, &room).await.map_err(msg)
}

/// Welche Nachrichten des Raums sich melden.
#[tauri::command]
pub async fn chat_mode(state: State<'_, Arc<AppState>>, room: String, mode: Mode) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::set_mode(&c, &room, mode).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_favourite(
    state: State<'_, Arc<AppState>>,
    room: String,
    on: bool,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::set_favourite(&c, &room, on).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_keywords(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<String>> {
    let c = chat(&state)?;
    manage::keywords(&c).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_keyword_set(
    state: State<'_, Arc<AppState>>,
    word: String,
    on: bool,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::set_keyword(&c, &word, on).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_pin(
    state: State<'_, Arc<AppState>>,
    room: String,
    event: String,
    on: bool,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::pin(&c, &room, &event, on).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_name(
    state: State<'_, Arc<AppState>>,
    room: String,
    name: String,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::set_name(&c, &room, &name).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_topic(
    state: State<'_, Arc<AppState>>,
    room: String,
    topic: String,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::set_topic(&c, &room, &topic).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_invite(
    state: State<'_, Arc<AppState>>,
    room: String,
    person: String,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::invite(&c, &room, &person).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_kick(
    state: State<'_, Arc<AppState>>,
    room: String,
    person: String,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::kick(&c, &room, &person).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_ban(
    state: State<'_, Arc<AppState>>,
    room: String,
    person: String,
    on: bool,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::ban(&c, &room, &person, on).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_role(
    state: State<'_, Arc<AppState>>,
    room: String,
    person: String,
    role: Role,
) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::set_role(&c, &room, &person, role)
        .await
        .map_err(msg)
}

#[tauri::command]
pub async fn chat_leave(state: State<'_, Arc<AppState>>, room: String) -> CmdResult<()> {
    let c = chat(&state)?;
    manage::leave(&c, &room).await.map_err(msg)
}

/// Kennung der ersten Nachricht ab einem Zeitpunkt.
#[tauri::command]
pub async fn chat_at_time(
    state: State<'_, Arc<AppState>>,
    room: String,
    time: u64,
) -> CmdResult<String> {
    let c = chat(&state)?;
    manage::at_time(&c, &room, time).await.map_err(msg)
}

/// Öffnet den Direktchat mit einer Person oder legt ihn verschlüsselt an.
#[tauri::command]
pub async fn chat_direct(state: State<'_, Arc<AppState>>, person: String) -> CmdResult<String> {
    let c = chat(&state)?;
    let room = rooms::direct(&c, &person).await.map_err(msg)?;
    Ok(room.room_id().to_string())
}

/// Räume eines Space, auch solche, in denen ich nicht bin.
#[tauri::command]
pub async fn chat_space_rooms(
    state: State<'_, Arc<AppState>>,
    space: String,
) -> CmdResult<Vec<Child>> {
    let c = chat(&state)?;
    spaces::children(&c, &space).await.map_err(msg)
}

/// Nimmt einen Raum in einen Space auf oder heraus.
#[tauri::command]
pub async fn chat_space_put(
    state: State<'_, Arc<AppState>>,
    space: String,
    room: String,
    on: bool,
) -> CmdResult<()> {
    let c = chat(&state)?;
    spaces::put(&c, &space, &room, on).await.map_err(msg)
}
