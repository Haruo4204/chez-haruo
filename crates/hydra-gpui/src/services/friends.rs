//! The friends of Chez Haruo's own server, once for the whole app: every view
//! observes this one list. Signed out, it does nothing.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Context, Entity, Global};
use hydra_core::friends::{
    self, Choice, Entered, Error, Live, News, Overview, Person, Presence, Profile, Server, Shows,
    Status,
};
use serde_json::{Value, json};

use crate::components::toast;
use crate::{app, ui_thread};

const KEPT: &str = "friendsAccount";
const OTHERS: &str = "friendsSeeOtherGames";
/// The play times friends were last told, so passing 100 hours is news once.
const TOLD: &str = "friendsHours";
/// The play times go out at most so often.
const GAMES_EVERY: Duration = Duration::from_secs(30 * 60);
/// Without the mouse or the keys for so long: away.
const AWAY: Duration = Duration::from_secs(10 * 60);
const LOOK: Duration = Duration::from_secs(30);
/// The preferences for being told: on, and off, until changed.
pub const ALERT_REQUESTS: &str = "friendRequestAlerts";
pub const ALERT_PLAYING: &str = "friendPlayingAlerts";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    SignedOut,
    /// Signed in, and the list was never read.
    Loading,
    Ready,
    /// The list couldn't be read, and there is none from before.
    Failed,
}

pub struct Friends {
    pub phase: Phase,
    /// Kept while the connection is lost: an old list says so.
    pub list: Overview,
    pub connected: bool,
    server: Server,
    session: Option<String>,
    live: Option<Arc<Live>>,
    status: Status,
    /// The list is being read; asked for once more meanwhile.
    reading: bool,
    stale: bool,
    /// The friend whose page is open, and what was read of them.
    pub open: Option<(String, Option<Result<Profile, Error>>)>,
    /// Read when Settings shows them.
    pub blocked: Vec<Person>,
    /// The store games as last sent, and when.
    games: Option<(Games, Instant)>,
}

/// `(shop:id, name, minutes)`
type Games = Vec<(String, String, i64)>;

struct FriendsGlobal(Entity<Friends>);

impl Global for FriendsGlobal {}

/// None: this build has no friends server.
pub fn entity(cx: &App) -> Option<Entity<Friends>> {
    cx.try_global::<FriendsGlobal>().map(|g| g.0.clone())
}

pub fn init(cx: &mut App) {
    let Some(server) = Server::new(hydra_store::http_client()) else {
        return;
    };
    let entity = cx.new(|_| Friends {
        phase: Phase::SignedOut,
        list: Overview::default(),
        connected: false,
        server,
        session: None,
        live: None,
        status: Status::default(),
        reading: false,
        stale: false,
        open: None,
        blocked: Vec::new(),
        games: None,
    });
    cx.set_global(FriendsGlobal(entity.clone()));
    if let Some(games) = super::games::entity(cx) {
        cx.observe(&games, |_, cx| look(cx)).detach();
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK).await;
            cx.update(|cx| {
                look(cx);
                tell_games(cx);
                // "for 5 minutes" goes on
                if let Some(friends) = self::entity(cx) {
                    friends.update(cx, |friends, cx| {
                        if friends.phase == Phase::Ready {
                            cx.notify();
                        }
                    });
                }
            });
        }
    })
    .detach();
    entity.update(cx, |friends, cx| {
        if let Some(session) = kept_session() {
            friends.enter(session, cx);
        }
    });
}

/// The network is back.
pub fn reconnect_now() {
    ui_thread::invoke(|cx| {
        if let Some(live) = entity(cx).and_then(|e| e.read(cx).live.clone()) {
            live.reconnect_now();
        }
    });
}

fn kept_session() -> Option<String> {
    let kept: Value = app::db().get(KEPT)?;
    let encrypted = kept.get("encrypted")?.as_bool()?;
    hydra_safe_storage::open(kept.get("session")?.as_str()?, encrypted)
}

/// Signed in at the next start too.
pub fn keep_session(session: &str) {
    match hydra_safe_storage::seal(session) {
        Ok((sealed, encrypted)) => {
            let kept = json!({ "session": sealed, "encrypted": encrypted });
            if let Err(error) = app::db().put(KEPT, &kept) {
                log::warn!("[Friends] the sign-in isn't kept: {error}");
            }
        }
        Err(error) => log::warn!("[Friends] the sign-in isn't kept: {error}"),
    }
}

/// Reads what the player does, and tells it when it changed.
fn look(cx: &mut App) {
    let Some(entity) = entity(cx) else { return };
    if entity.read(cx).session.is_none() {
        return;
    }
    let me = &entity.read(cx).list.me;
    // what friends don't see stays on this PC
    let hidden = !me.shows.game || !me.shows.online || me.status == Choice::Offline;
    let status = Status {
        away: idle() >= AWAY,
        game: if hidden { None } else { playing(cx) },
    };
    entity.update(cx, |friends, _| {
        friends.status = status.clone();
        if let Some(live) = &friends.live {
            live.set_status(status);
        }
    });
}

/// Whether friends may see games from outside a store. Kept on this PC.
pub fn shows_others() -> bool {
    app::db().get(OTHERS) == Some(true)
}

pub fn show_others(on: bool, cx: &mut App) {
    if let Err(error) = app::db().put(OTHERS, &on) {
        log::warn!("[Friends] the choice isn't kept: {error}");
    }
    if let Some(friends) = entity(cx) {
        friends.update(cx, |friends, cx| {
            // the games are told again, with or without them
            friends.games = None;
            cx.notify();
        });
    }
    look(cx);
}

fn playing(cx: &App) -> Option<(String, String)> {
    let games = super::games::entity(cx)?;
    let games = games.read(cx);
    let shown = games.shown.iter().chain(&games.running);
    shown
        .filter_map(|id| id.split_once(':'))
        .filter_map(|(shop, id)| app::find_library_game(shop, id))
        .find_map(|group| friends::shown_game(&group.game.0, shows_others()))
}

/// A game started: news for friends, if it came from a store.
pub fn on_game_opened(id: &str, cx: &mut App) {
    let game = id
        .split_once(':')
        .and_then(|(shop, id)| app::find_library_game(shop, id))
        .and_then(|group| friends::shown_game(&group.game.0, shows_others()));
    if let Some(game) = game {
        tell("started", game, String::new(), cx);
    }
}

pub fn on_unlocked(notice: &hydra_core::achievement_watcher::UnlockNotice, cx: &mut App) {
    let (shop, id) = &notice.game;
    let game = app::find_library_game(shop, id)
        .and_then(|g| friends::shown_game(&g.game.0, shows_others()));
    let Some(game) = game else { return };
    if notice.total_count > 0 && notice.unlocked_count == notice.total_count {
        tell("finished", game, String::new(), cx);
        return;
    }
    // a whole list read at once is no news
    if let Some(last) = notice.achievements.last() {
        tell("achievement", game, last.title.clone(), cx);
    }
}

fn tell(kind: &'static str, game: (String, String), detail: String, cx: &App) {
    let Some(entity) = entity(cx) else { return };
    let friends = entity.read(cx);
    let me = &friends.list.me;
    let hidden = !me.shows.game || !me.shows.online || me.status == Choice::Offline;
    let Some(session) = friends.session.clone().filter(|_| !hidden) else {
        return;
    };
    let server = friends.server.clone();
    std::thread::spawn(move || {
        if let Err(error) = server.tell(&session, kind, &game, &detail) {
            log::info!("[Friends] {kind} isn't told: {error:?}");
        }
    });
}

/// The library's store games and their play time, when friends may know of
/// them and they changed.
fn tell_games(cx: &mut App) {
    let Some(entity) = entity(cx) else { return };
    let friends = entity.read(cx);
    let shows = friends.list.me.shows;
    let Some(session) = friends.session.clone() else {
        return;
    };
    if friends.phase != Phase::Ready || (!shows.hours && !shows.shared) {
        return;
    }
    if (friends.games.as_ref()).is_some_and(|(_, at)| at.elapsed() < GAMES_EVERY) {
        return;
    }
    let library = app::library();
    // not read yet: nothing is told, instead of that there are no games
    if library.is_empty() {
        return;
    }
    let mut games: Games = library
        .iter()
        .filter_map(|group| {
            let (game, title) = friends::shown_game(&group.game.0, shows_others())?;
            let minutes = (group.game.displayed_play_time() / 60_000.0) as i64;
            Some((game, title, if shows.hours { minutes } else { 0 }))
        })
        .collect();
    games.sort();
    games.dedup_by(|a, b| a.0 == b.0);
    if (friends.games.as_ref()).is_some_and(|(sent, _)| *sent == games) {
        return;
    }
    if shows.hours {
        let before: Option<HashMap<String, i64>> = app::db().get(TOLD);
        for (game, title, minutes) in &games {
            let passed = (before.as_ref())
                .and_then(|before| friends::milestone(*before.get(game)?, *minutes));
            if let Some(hours) = passed {
                tell(
                    "hours",
                    (game.clone(), title.clone()),
                    hours.to_string(),
                    cx,
                );
            }
        }
        let now: HashMap<&String, i64> = games.iter().map(|(g, _, m)| (g, *m)).collect();
        let _ = app::db().put(TOLD, &now);
    }
    let server = friends.server.clone();
    let sent = games.clone();
    entity.update(cx, |friends, _| {
        friends.games = Some((games, Instant::now()))
    });
    std::thread::spawn(move || {
        if let Err(error) = server.put_games(&session, &sent) {
            log::info!("[Friends] the games aren't told: {error:?}");
        }
    });
}

/// The game a friend is in now and wasn't before.
fn started(before: &Presence, now: &Presence) -> Option<String> {
    let game = now.game.as_ref()?;
    let same = before
        .game
        .as_ref()
        .is_some_and(|old| old.game == game.game);
    (!same).then(|| game.title.clone())
}

#[cfg(windows)]
fn idle() -> Duration {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last` has its size set and lives through the call
    let read = unsafe { GetLastInputInfo(&mut last) } != 0;
    if !read {
        return Duration::ZERO;
    }
    // SAFETY: takes nothing
    let now = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() };
    Duration::from_millis(u64::from(now.wrapping_sub(last.dwTime)))
}

#[cfg(not(windows))]
fn idle() -> Duration {
    Duration::ZERO
}

impl Friends {
    pub fn server(&self) -> Server {
        self.server.clone()
    }

    /// Someone signed in, up, or in again with their code.
    pub fn entered(&mut self, entered: &Entered, cx: &mut Context<Self>) {
        keep_session(&entered.session);
        self.list = Overview {
            me: entered.me.clone(),
            ..Overview::default()
        };
        self.enter(entered.session.clone(), cx);
    }

    fn enter(&mut self, session: String, cx: &mut Context<Self>) {
        self.leave();
        self.phase = Phase::Loading;
        let weak = cx.entity().downgrade();
        let live = Live::start(&self.server, &session, self.status.clone(), move |news| {
            let weak = weak.clone();
            ui_thread::invoke(move |cx| {
                let _ = weak.update(cx, |friends, cx| friends.heard(news, cx));
            });
        });
        self.live = Some(live);
        self.session = Some(session);
        self.read(cx);
        cx.notify();
        cx.defer(look);
    }

    fn leave(&mut self) {
        if let Some(live) = self.live.take() {
            live.stop();
        }
        self.session = None;
        self.connected = false;
        self.reading = false;
        self.stale = false;
        self.open = None;
        self.blocked.clear();
        self.games = None;
        crate::friends::pictures::forget();
    }

    fn signed_out(&mut self, cx: &mut Context<Self>) {
        self.leave();
        self.phase = Phase::SignedOut;
        self.list = Overview::default();
        let _ = app::db().delete(KEPT);
        let _ = app::db().delete(TOLD);
        cx.notify();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.session.clone() {
            let server = self.server.clone();
            std::thread::spawn(move || {
                let _ = server.sign_out(&session);
            });
        }
        self.signed_out(cx);
    }

    fn heard(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Connected => {
                self.connected = true;
                crate::friends::pictures::try_again();
                self.read(cx);
                self.read_open(cx);
            }
            News::Lost => self.connected = false,
            News::SignedOut => self.signed_out(cx),
            News::List => {
                self.read(cx);
                self.read_open(cx);
            }
            News::Presence(id, presence) => {
                match self.list.friends.iter_mut().find(|friend| friend.id == id) {
                    Some(friend) => {
                        let started = started(&friend.presence, &presence);
                        friend.presence = presence;
                        if let Some(game) = started
                            && self.list.me.status != Choice::Busy
                            && self.status.game.is_none()
                            && app::preference(ALERT_PLAYING)
                        {
                            super::notify::friend_started_playing(&friend.name, None, Some(game));
                        }
                    }
                    None => self.read(cx),
                }
                // they started or left a game: their page has news
                if self.open.as_ref().is_some_and(|(open, _)| *open == id) {
                    self.read_open(cx);
                }
                // a list on its way may be older than this
                self.stale |= self.reading;
            }
        }
        cx.notify();
    }

    /// Reads the list again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.reading {
            self.stale = true;
            return;
        }
        self.reading = true;
        let server = self.server.clone();
        let asked = session.clone();
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "friends-list",
            move || server.overview(&asked),
            move |answer, cx| {
                let _ = weak.update(cx, |friends, cx| {
                    // someone else signed in meanwhile
                    if friends.session.as_ref() == Some(&session) {
                        friends.got(answer, cx);
                    }
                });
            },
        );
    }

    fn got(&mut self, answer: Result<Overview, Error>, cx: &mut Context<Self>) {
        self.reading = false;
        match answer {
            Ok(list) => {
                if self.phase == Phase::Ready {
                    for request in &list.incoming {
                        if self.list.incoming.iter().all(|old| old.id != request.id) {
                            let name = request.name.clone().into();
                            toast::success(app::tr_with("friends.asks", &[("name", name)]), cx);
                            // the window isn't in front to show it
                            if cx.active_window().is_none()
                                && list.me.status != Choice::Busy
                                && super::prefs::get().get(ALERT_REQUESTS)
                                    != Some(&Value::Bool(false))
                            {
                                super::notify::new_friend_request(&request.name, None);
                            }
                        }
                    }
                }
                self.list = list;
                self.phase = Phase::Ready;
                cx.defer(|cx| {
                    look(cx);
                    tell_games(cx);
                });
            }
            Err(error) if error.is_signed_out() => {
                self.signed_out(cx);
                return;
            }
            Err(_) if self.phase == Phase::Loading => self.phase = Phase::Failed,
            Err(_) => {}
        }
        if std::mem::take(&mut self.stale) {
            self.read(cx);
        }
        cx.notify();
    }

    /// "Try again".
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Loading;
        if let Some(live) = &self.live {
            live.reconnect_now();
        }
        self.read(cx);
        cx.notify();
    }

    /// Does `work` with the session on a worker, then says how it went.
    pub fn with_server<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Server, &str) -> Result<T, Error> + Send + 'static,
        done: impl FnOnce(Result<T, Error>, &mut App) + Send + 'static,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let server = self.server.clone();
        ui_thread::spawn("friends-do", move || work(&server, &session), done);
    }

    /// Something that changes the lists; the server then says so to
    /// everyone it touches.
    pub fn change(
        &mut self,
        work: impl FnOnce(&Server, &str) -> Result<(), Error> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        self.with_server(work, move |answer, cx| {
            if let Err(error) = answer {
                toast::error(crate::friends::why(&error), cx);
            }
            let _ = weak.update(cx, |friends, cx| {
                friends.read(cx);
                friends.read_blocked(cx);
            });
        });
    }

    pub fn set_shows(&mut self, shows: Shows, cx: &mut Context<Self>) {
        self.list.me.shows = shows;
        // the server forgets the games, or needs them
        self.games = None;
        cx.notify();
        cx.defer(look);
        self.change(move |server, session| server.set_shows(session, shows), cx);
    }

    pub fn set_status(&mut self, status: Choice, cx: &mut Context<Self>) {
        self.list.me.status = status;
        cx.notify();
        cx.defer(look);
        self.change(
            move |server, session| server.set_status(session, status),
            cx,
        );
    }

    /// The page of `id` is shown.
    pub fn open(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.open.as_ref().map(|(open, _)| open) == id.as_ref() {
            return;
        }
        self.open = id.map(|id| (id, None));
        self.read_open(cx);
    }

    pub fn read_open(&mut self, cx: &mut Context<Self>) {
        let Some((id, _)) = self.open.clone() else {
            return;
        };
        let weak = cx.entity().downgrade();
        let asked = id.clone();
        self.with_server(
            move |server, session| server.profile(session, &asked),
            move |answer, cx| {
                let _ = weak.update(cx, |friends, cx| {
                    if let Some((open, read)) = &mut friends.open
                        && *open == id
                    {
                        // what was read before stays when the answer is lost
                        if answer.is_ok() || !matches!(read, Some(Ok(_))) {
                            *read = Some(answer);
                        }
                        cx.notify();
                    }
                });
            },
        );
    }

    pub fn read_blocked(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        self.with_server(
            |server, session| server.blocked(session),
            move |answer, cx| {
                let _ = weak.update(cx, |friends, cx| {
                    if let Ok(blocked) = answer {
                        friends.blocked = blocked;
                        cx.notify();
                    }
                });
            },
        );
    }

    /// The account is erased on the server.
    pub fn erased(&mut self, cx: &mut Context<Self>) {
        self.signed_out(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_told_once() {
        let playing = |game: &str| {
            let game = hydra_core::friends::Playing {
                game: game.into(),
                title: format!("the game {game}"),
                since: 0,
            };
            Presence {
                game: Some(game),
                ..Presence::default()
            }
        };
        let none = Presence::default();
        assert_eq!(started(&none, &playing("a")).as_deref(), Some("the game a"));
        assert_eq!(started(&playing("a"), &playing("a")), None);
        assert!(started(&playing("a"), &playing("b")).is_some());
        assert_eq!(started(&playing("a"), &none), None);
    }
}
