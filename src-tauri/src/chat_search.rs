//! Suche im Chat und Speichergrenze für die Oberfläche (#215). Die
//! Einstellungen liegen im Tresor, weil sie nur entsperrt gebraucht werden.

use std::sync::{Arc, Mutex, MutexGuard};

use chatkern::Chat;
use chatkern::search::{self, Hit, Limit, Plan, Progress, Range};
use mailkern::store::{Db, get_setting, set_setting};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::watch;

use crate::chat::{self, msg};
use crate::{AppState, CmdResult};

const KEY: &str = "chat.search";
/// Neuer Stand ([`SearchView`]).
const EVENT: &str = "chat-search";

/// Läuft das Nachladen, und wie weit ist es?
pub(crate) struct SearchState {
    plan: watch::Sender<Plan>,
    progress: Mutex<Progress>,
}

impl Default for SearchState {
    fn default() -> Self {
        SearchState {
            plan: watch::Sender::new(Plan::default()),
            progress: Mutex::default(),
        }
    }
}

impl SearchState {
    fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn clear(&self) {
        *self.progress() = Progress::default();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchSettings {
    range: Range,
    limit: Limit,
    paused: bool,
}

#[derive(Clone, Copy, Serialize)]
pub struct SearchView {
    settings: SearchSettings,
    progress: Progress,
}

/// Unlesbares zählt als Standard: Die Suche darf daran nicht scheitern.
fn load(state: &AppState) -> SearchSettings {
    let raw = chat::db(state).and_then(|d| d.run(|c| get_setting(c, KEY)).map_err(chat::kern));
    raw.ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Größe, auf die sich der Speicher beim Öffnen beschränkt.
pub(crate) fn limit(state: &AppState) -> Limit {
    load(state).limit
}

fn view(state: &AppState) -> SearchView {
    SearchView {
        settings: load(state),
        progress: *state.chat.search.progress(),
    }
}

/// Lädt den Verlauf für die Suche, solange die Verbindung besteht.
pub(crate) async fn run(app: &AppHandle, chat: &Chat) {
    let state = app.state::<Arc<AppState>>();
    let s = &state.chat.search;
    let plan = s.plan.subscribe();
    s.plan.send_replace(plan_of(load(&state)));
    search::run(chat, plan, |p| {
        let state = app.state::<Arc<AppState>>();
        *state.chat.search.progress() = p;
        let _ = app.emit(EVENT, view(&state));
    })
    .await;
}

fn plan_of(s: SearchSettings) -> Plan {
    Plan {
        range: s.range,
        limit: s.limit,
        paused: s.paused,
    }
}

#[tauri::command]
pub async fn chat_search_state(state: State<'_, Arc<AppState>>) -> CmdResult<SearchView> {
    chat::db(&state)?;
    Ok(view(&state))
}

#[tauri::command]
pub async fn chat_search_set(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    settings: SearchSettings,
) -> CmdResult<SearchView> {
    // Aufräumen geht nur beim Öffnen des Speichers; ist er zu, geschieht es
    // dann ohnehin. Gemessen wird vor dem Speichern: Scheitert das, bleibt die
    // Einstellung, wie sie war.
    let over = match state.chat.open() {
        Some(c) => search::exceeds(&c, settings.limit).await.map_err(msg)?,
        None => false,
    };
    let text = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    chat::db(&state)?
        .run(|c| set_setting(c, KEY, &text))
        .map_err(chat::kern)?;
    if over {
        chat::restart(&app).await;
    }
    state.chat.search.plan.send_replace(plan_of(settings));
    Ok(view(&state))
}

/// Durchsucht die Nachrichten auf dem Gerät im eingestellten Zeitraum.
#[tauri::command]
pub async fn chat_search(
    state: State<'_, Arc<AppState>>,
    text: String,
    room: Option<String>,
    sender: Option<String>,
) -> CmdResult<Vec<Hit>> {
    let c = crate::chat_rooms::chat(&state)?;
    let range = load(&state).range;
    search::find(&c, &text, range, room.as_deref(), sender.as_deref())
        .await
        .map_err(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn einstellungen_mit_standard() {
        let s: SearchSettings = serde_json::from_str("{}").unwrap();
        assert_eq!((s.range, s.limit), (Range::HalfYear, Limit::Two));
        let s: SearchSettings =
            serde_json::from_str(r#"{"range":"all","limit":"10","paused":true}"#).unwrap();
        assert_eq!((s.range, s.limit), (Range::All, Limit::Ten));
        assert!(s.paused);
        assert!(serde_json::from_str::<SearchSettings>(r#"{"limit":"3"}"#).is_err());
    }
}
