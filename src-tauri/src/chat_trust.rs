//! Geräte und Personen bestätigen, Schlüssel wiederherstellen (#215, Schritt
//! 4). Der Kern steht in `chatkern::trust`. Der Wiederherstellungsschlüssel
//! geht einmal an die Oberfläche; gespeichert wird er nicht.

use std::sync::{Arc, Mutex, MutexGuard};

use chatkern::Chat;
use chatkern::timeline::Person;
use chatkern::trust::{
    self, Compare, IdentityResetHandle, Known, OwnDevice, Reset, Stage, Trust, With,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroizing;

use crate::chat::msg;
use crate::chat_rooms::chat;
use crate::{AppState, CmdResult};

/// Neuer Stand ([`TrustView`]).
const EVENT: &str = "chat-trust";

#[derive(Default)]
pub(crate) struct TrustState {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    trust: Trust,
    compare: Option<Active>,
    reset: Option<Arc<IdentityResetHandle>>,
}

/// Der Vergleich, den die Oberfläche zeigt; höchstens einer.
struct Active {
    compare: Arc<Compare>,
    stage: Stage,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl Active {
    fn ended(&self) -> bool {
        matches!(self.stage, Stage::Done | Stage::Cancelled(_))
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TrustState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn clear(&self) {
        *self.lock() = Inner::default();
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustView {
    #[serde(flatten)]
    trust: Trust,
    compare: Option<CompareView>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CompareView {
    person: Person,
    own: bool,
    incoming: bool,
    #[serde(flatten)]
    stage: Stage,
}

fn view(i: &Inner) -> TrustView {
    TrustView {
        trust: i.trust,
        compare: i.compare.as_ref().map(|a| CompareView {
            person: a.compare.who.clone(),
            own: a.compare.own,
            incoming: a.compare.incoming,
            stage: a.stage.clone(),
        }),
    }
}

pub(crate) fn emit(app: &AppHandle) {
    let v = view(&app.state::<Arc<AppState>>().chat.trust.lock());
    let _ = app.emit(EVENT, v);
}

/// Hält den Stand aktuell und nimmt Anfragen an, bis der Tresor sperrt.
pub(crate) async fn run(app: &AppHandle, chat: &Arc<Chat>) {
    let state = app.state::<Arc<AppState>>();
    tokio::join!(
        trust::watch(chat, |t| {
            state.chat.trust.lock().trust = t;
            emit(app);
        }),
        trust::requests(chat, |c| {
            // Ein laufender Vergleich geht vor; die andere Seite erfährt es.
            if let Err(c) = show(app, chat, c) {
                let chat = Arc::clone(chat);
                tauri::async_runtime::spawn(async move { c.cancel(&chat).await });
            }
        }),
    );
}

/// Zeigt und führt einen Vergleich. `Err`: Es läuft schon einer.
fn show(app: &AppHandle, chat: &Arc<Chat>, c: Compare) -> Result<(), Box<Compare>> {
    let state = app.state::<Arc<AppState>>();
    let mut i = state.chat.trust.lock();
    if i.compare.as_ref().is_some_and(|a| !a.ended()) {
        return Err(Box::new(c));
    }
    let c = Arc::new(c);
    let (a, chat, c2) = (app.clone(), Arc::clone(chat), Arc::clone(&c));
    let task = tauri::async_runtime::spawn(async move {
        c2.follow(&chat, |stage| {
            let state = a.state::<Arc<AppState>>();
            let mut i = state.chat.trust.lock();
            match &mut i.compare {
                Some(x) if Arc::ptr_eq(&x.compare, &c2) => x.stage = stage,
                _ => return,
            }
            drop(i);
            emit(&a);
        })
        .await;
    });
    i.compare = Some(Active {
        stage: if c.incoming {
            Stage::Asked
        } else {
            Stage::Waiting
        },
        compare: c,
        task,
    });
    drop(i);
    emit(app);
    Ok(())
}

/// Verbindung und Vergleich. Die Anfragen des Vergleichs enden mit der Sitzung
/// dieser Verbindung.
fn active(state: &AppState) -> CmdResult<(Arc<Chat>, Arc<Compare>)> {
    let c = chat(state)?;
    let i = state.chat.trust.lock();
    let a = i.compare.as_ref().filter(|a| !a.ended());
    a.map(|a| (c, Arc::clone(&a.compare)))
        .ok_or_else(|| msg(chatkern::Error::NoCompare))
}

#[tauri::command]
pub fn chat_trust(state: State<'_, Arc<AppState>>) -> CmdResult<TrustView> {
    chat(&state)?.client().map_err(msg)?;
    Ok(view(&state.chat.trust.lock()))
}

#[tauri::command]
pub async fn chat_devices(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<OwnDevice>> {
    trust::devices(&*chat(&state)?).await.map_err(msg)
}

/// Startet einen Vergleich: mit einer Person oder, ohne, mit den eigenen
/// anderen Geräten.
#[tauri::command]
pub async fn chat_compare_start(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    person: Option<String>,
) -> CmdResult<()> {
    let busy = || "Es läuft schon ein Vergleich.".to_owned();
    if active(&state).is_ok() {
        return Err(busy());
    }
    let c = chat(&state)?;
    let with = person.as_deref().map_or(With::Own, With::Person);
    let compare = Compare::ask(&c, with).await.map_err(msg)?;
    if let Err(x) = show(&app, &c, compare) {
        x.cancel(&c).await;
        return Err(busy());
    }
    Ok(())
}

#[tauri::command]
pub async fn chat_compare_accept(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let (chat, c) = active(&state)?;
    c.accept(&chat).await.map_err(msg)
}

#[tauri::command]
pub async fn chat_compare_answer(state: State<'_, Arc<AppState>>, same: bool) -> CmdResult<()> {
    let (chat, c) = active(&state)?;
    c.answer(&chat, same).await.map_err(msg)
}

/// Bricht den Vergleich ab oder schließt einen beendeten.
#[tauri::command]
pub async fn chat_compare_close(app: AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    if let Ok((chat, c)) = active(&state) {
        c.cancel(&chat).await;
    }
    state.chat.trust.lock().compare = None;
    emit(&app);
    Ok(())
}

/// Richtet die Wiederherstellung ein oder ersetzt den Schlüssel. Die Antwort
/// ist der Schlüssel.
#[tauri::command]
pub async fn chat_recovery_create(
    state: State<'_, Arc<AppState>>,
    replace: bool,
) -> CmdResult<String> {
    let c = chat(&state)?;
    let key = if replace {
        trust::new_recovery_key(&c).await
    } else {
        trust::set_up_recovery(&c).await
    };
    Ok(key.map_err(msg)?.to_string())
}

/// Bestätigt dieses Gerät mit dem Wiederherstellungsschlüssel.
#[tauri::command]
pub async fn chat_recover(state: State<'_, Arc<AppState>>, key: String) -> CmdResult<()> {
    let key = Zeroizing::new(key);
    trust::recover(&*chat(&state)?, &key).await.map_err(msg)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ResetStep {
    Done,
    /// Weiter mit dem Passwort des Kontos.
    Password,
    /// Weiter mit der Zustimmung im Browser, der schon offen ist.
    Browser,
}

/// Beginnt mit einer neuen Identität; danach [`chat_reset_finish`].
#[tauri::command]
pub async fn chat_reset(app: AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<ResetStep> {
    let c = chat(&state)?;
    let (step, h) = match trust::reset(&c).await.map_err(msg)? {
        Reset::Done => return Ok(ResetStep::Done),
        Reset::Password(h) => (ResetStep::Password, h),
        Reset::Browser(url, h) => {
            app.opener()
                .open_url(url.as_str(), None::<&str>)
                .map_err(|_| msg(chatkern::Error::Browser))?;
            (ResetStep::Browser, h)
        }
    };
    state.chat.trust.lock().reset = Some(Arc::from(h));
    Ok(step)
}

/// Mit Browser kehrt das nach der Zustimmung dort zurück.
#[tauri::command]
pub async fn chat_reset_finish(
    state: State<'_, Arc<AppState>>,
    password: Option<String>,
) -> CmdResult<()> {
    let password = password.map(Zeroizing::new);
    let c = chat(&state)?;
    let h = state.chat.trust.lock().reset.clone();
    let h = h.ok_or_else(|| "Das Zurücksetzen läuft nicht mehr.".to_owned())?;
    trust::finish_reset(&c, &h, password.as_ref().map(|p| p.as_str()))
        .await
        .map_err(msg)?;
    state.chat.trust.lock().reset = None;
    Ok(())
}

#[tauri::command]
pub async fn chat_reset_cancel(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let h = state.chat.trust.lock().reset.take();
    if let Some(h) = h {
        h.cancel().await;
    }
    Ok(())
}

/// Wie weit die Identität einer Person feststeht.
#[tauri::command]
pub async fn chat_known(state: State<'_, Arc<AppState>>, person: String) -> CmdResult<Known> {
    trust::known(&*chat(&state)?, &person).await.map_err(msg)
}

/// Nimmt die neue Identität einer Person hin.
#[tauri::command]
pub async fn chat_known_accept(state: State<'_, Arc<AppState>>, person: String) -> CmdResult<()> {
    trust::accept_change(&*chat(&state)?, &person)
        .await
        .map_err(msg)
}
