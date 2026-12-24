//! Chez Haruo's own friends server (`server/`): signing up and in, the
//! friends list, and the live connection that tells who is here. Nothing here
//! runs until the player signs in, and nothing of it is Hydra's.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::Message;

use crate::realtime::{full_jitter_delay, is_timeout, open_stream, random};

const TIMEOUT: Duration = Duration::from_secs(20);
/// How many pixels a side a person's picture has.
pub const PICTURE: u32 = 192;
/// How often the connection looks for something to send.
const POLL: Duration = Duration::from_millis(500);
/// The server answers these without waking up.
const HEARTBEAT: Duration = Duration::from_secs(45);
/// How many times the password is hashed before it leaves this PC.
const ROUNDS: u32 = 600_000;
pub const SHORTEST_PASSWORD: usize = 10;

/// The server's address, or none: then the app has no friends at all.
pub fn address() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(address) = std::env::var("HYDRA_FRIENDS_SERVER") {
        return Some(address);
    }
    let address = hydra_brand::FRIENDS_SERVER;
    (!address.is_empty()).then(|| address.to_string())
}

/// This PC's own server: a test run may talk to it.
fn is_here(address: &str) -> bool {
    reqwest::Url::parse(address)
        .is_ok_and(|url| matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shows {
    pub online: bool,
    pub game: bool,
    pub hours: bool,
    /// The games both have.
    pub shared: bool,
}

/// What the player chose to be to their friends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    #[default]
    Online,
    Idle,
    Busy,
    /// Nobody sees they are here; they still see everyone.
    Offline,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub id: String,
    pub name: String,
    pub code: String,
    pub picture: String,
    #[serde(default)]
    pub status: Choice,
    pub shows: Shows,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playing {
    /// `steam:620`
    pub game: String,
    pub title: String,
    #[serde(default)]
    pub since: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Playing,
    Online,
    Away,
    Busy,
    #[default]
    Offline,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence {
    pub state: State,
    pub game: Option<Playing>,
    /// Playing, and not to be disturbed.
    #[serde(default)]
    pub busy: bool,
    /// Offline: when they last were here, if they show it.
    pub seen: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Friend {
    pub id: String,
    pub name: String,
    pub picture: String,
    #[serde(default)]
    pub presence: Presence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub name: String,
    pub picture: String,
    pub sent: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    pub me: Me,
    pub friends: Vec<Friend>,
    pub incoming: Vec<Request>,
    pub outgoing: Vec<Request>,
}

/// Someone found, or blocked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub picture: String,
}

/// A game both have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub game: String,
    pub title: String,
    /// How long the friend played it, if they show it.
    pub minutes: Option<i64>,
}

/// Something a friend did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub kind: String,
    pub game: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    pub at: i64,
}

/// A friend's page. What they don't show isn't there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub shared: Option<Vec<Shared>>,
    pub minutes: Option<i64>,
    pub activity: Option<Vec<Event>>,
}

/// What came of asking to be friends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Sent,
    /// They had asked too.
    Friends,
}

/// The hours of a game that are news.
const MILESTONES: [i64; 8] = [10, 25, 50, 100, 250, 500, 1000, 2000];

/// The milestone passed between two play times, in hours.
pub fn milestone(before: i64, now: i64) -> Option<i64> {
    let passed = |hours: &&i64| before < **hours * 60 && now >= **hours * 60;
    MILESTONES.iter().rev().find(passed).copied()
}

/// The part of the list a friend is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Playing,
    Online,
    Offline,
}

/// The friends whose name has `search` in it, in their groups; empty groups
/// are left out. By name, those offline by when they were last here.
pub fn grouped<'a>(friends: &'a [Friend], search: &str) -> Vec<(Group, Vec<&'a Friend>)> {
    let search = search.trim().to_lowercase();
    let name = |friend: &Friend| friend.name.to_lowercase();
    [Group::Playing, Group::Online, Group::Offline]
        .into_iter()
        .filter_map(|group| {
            let mut some: Vec<&Friend> = friends
                .iter()
                .filter(|friend| name(friend).contains(&search))
                .filter(|friend| match friend.presence.state {
                    State::Playing => group == Group::Playing,
                    State::Online | State::Away | State::Busy => group == Group::Online,
                    State::Offline => group == Group::Offline,
                })
                .collect();
            some.sort_by_cached_key(|friend| {
                let seen = match group {
                    Group::Offline => -friend.presence.seen.unwrap_or(0),
                    _ => 0,
                };
                (seen, name(friend))
            });
            (!some.is_empty()).then_some((group, some))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server can't be reached.
    Offline,
    /// It said no, and why (`name_taken`).
    Refused(String),
}

impl Error {
    pub fn is_signed_out(&self) -> bool {
        matches!(self, Error::Refused(why) if why == "signed_out")
    }
}

/// Whether a name can be one: as the server sees it.
pub fn name_is_fine(name: &str) -> bool {
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    (3..=20).contains(&name.len())
        && edge(name.chars().next())
        && edge(name.chars().last())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weak {
    Short,
    Common,
}

/// What is wrong with a new password.
pub fn weakness(name: &str, password: &str) -> Option<Weak> {
    const COMMON: [&str; 12] = [
        "password",
        "qwerty",
        "123456",
        "111111",
        "abc123",
        "iloveyou",
        "letmein",
        "football",
        "welcome",
        "monkey",
        "dragon",
        "minecraft",
    ];
    if password.chars().count() < SHORTEST_PASSWORD {
        return Some(Weak::Short);
    }
    // what is left without the usual words, the name and repeated letters
    let mut left = password.to_lowercase();
    if name.len() >= 3 {
        left = left.replace(&name.to_lowercase(), "");
    }
    for word in COMMON {
        left = left.replace(word, "");
    }
    let mut different: Vec<char> = left.chars().collect();
    different.sort_unstable();
    different.dedup();
    (left.chars().count() < 4 || different.len() < 4).then_some(Weak::Common)
}

/// What is sent instead of the password. The name is in it, so the same
/// password gives two people different keys.
fn key(name: &str, secret: &str) -> String {
    let salt = format!("chezharuo:friends:{}", name.to_lowercase());
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(secret.as_bytes(), salt.as_bytes(), ROUNDS, &mut out);
    out.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A code that opens the account when the password is forgotten:
/// `XXXX-XXXX-XXXX-XXXX-XXXX`.
fn new_recovery() -> String {
    const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    // two random ids: their fixed bits (in bytes 6 and 8) are left out
    let bytes = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()].map(uuid::Uuid::into_bytes);
    let letters: Vec<char> = bytes
        .iter()
        .flat_map(|id| id.iter().enumerate())
        .filter(|(at, _)| !matches!(at, 6 | 8))
        .map(|(_, byte)| LETTERS[usize::from(byte % 32)] as char)
        .take(20)
        .collect();
    letters
        .chunks(4)
        .map(|four| four.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// A typed recovery code, however it was written.
fn plain_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Someone just signed in: what to keep, and who they are.
#[derive(Clone, Debug, Deserialize)]
pub struct Entered {
    pub session: String,
    pub me: Me,
    /// To be written down; shown once.
    #[serde(skip)]
    pub recovery: Option<String>,
}

/// The server's answer, or why there is none.
fn answered(sent: reqwest::Result<Response>) -> Result<Response, Error> {
    let response = sent.map_err(|error| {
        log::info!("[Friends] no answer: {}", error.without_url());
        Error::Offline
    })?;
    if response.status().is_success() {
        return Ok(response);
    }
    if response.status().is_server_error() {
        log::warn!("[Friends] the server answered {}", response.status());
        return Err(Error::Offline);
    }
    let why = response
        .json::<Value>()
        .ok()
        .and_then(|body| body.get("error")?.as_str().map(str::to_string));
    Err(Error::Refused(why.unwrap_or_else(|| "unknown".into())))
}

#[derive(Clone)]
pub struct Server {
    http: Client,
    address: String,
}

impl Server {
    /// None: there is no server, or this is a test run and it isn't here.
    pub fn new(http: Client) -> Option<Self> {
        let address = address()?;
        if !is_here(&address)
            && (!address.starts_with("https://") || crate::test_mode::skip("friends server"))
        {
            return None;
        }
        Some(Server {
            http,
            address: address.trim_end_matches('/').to_string(),
        })
    }

    fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        session: Option<&str>,
        body: Option<&Value>,
    ) -> Result<Response, Error> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.address))
            .timeout(TIMEOUT);
        if let Some(session) = session {
            request = request.bearer_auth(session);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        answered(request.send())
    }

    fn enter(&self, path: &str, body: &Value) -> Result<Entered, Error> {
        self.call(reqwest::Method::POST, path, None, Some(body))?
            .json()
            .map_err(|_| Error::Offline)
    }

    pub fn sign_up(&self, name: &str, password: &str, picture: &str) -> Result<Entered, Error> {
        let code = new_recovery();
        let mut entered = self.enter(
            "/sign-up",
            &json!({
                "name": name,
                "key": key(name, password),
                "recovery": key(name, &plain_code(&code)),
                "picture": picture,
            }),
        )?;
        entered.recovery = Some(code);
        Ok(entered)
    }

    pub fn sign_in(&self, name: &str, password: &str) -> Result<Entered, Error> {
        self.enter(
            "/sign-in",
            &json!({ "name": name, "key": key(name, password) }),
        )
    }

    /// A new password with the recovery code, which is used up: there is a
    /// new one.
    pub fn recover(&self, name: &str, code: &str, password: &str) -> Result<Entered, Error> {
        let next = new_recovery();
        let mut entered = self.enter(
            "/recover",
            &json!({
                "name": name,
                "key": key(name, &plain_code(code)),
                "new_key": key(name, password),
                "new_recovery": key(name, &plain_code(&next)),
            }),
        )?;
        entered.recovery = Some(next);
        Ok(entered)
    }

    pub fn sign_out(&self, session: &str) -> Result<(), Error> {
        self.call(reqwest::Method::POST, "/sign-out", Some(session), None)
            .map(|_| ())
    }

    fn ask_for<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        session: &str,
        body: Option<&Value>,
    ) -> Result<T, Error> {
        self.call(method, path, Some(session), body)?
            .json()
            .map_err(|_| Error::Offline)
    }

    fn put(&self, path: &str, session: &str, body: Option<&Value>) -> Result<(), Error> {
        self.call(reqwest::Method::PUT, path, Some(session), body)
            .map(|_| ())
    }

    fn delete(&self, path: &str, session: &str, body: Option<&Value>) -> Result<(), Error> {
        self.call(reqwest::Method::DELETE, path, Some(session), body)
            .map(|_| ())
    }

    pub fn profile(&self, session: &str, id: &str) -> Result<Profile, Error> {
        let path = format!("/friends/{id}");
        self.ask_for(reqwest::Method::GET, &path, session, None)
    }

    /// By name or by code. The text is in the address, so only what a name
    /// or a code can have goes out.
    pub fn find(&self, session: &str, who: &str) -> Result<Person, Error> {
        let who = who.trim().replace(' ', "-");
        let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if who.is_empty() || who.len() > 40 || !who.chars().all(fine) {
            return Err(Error::Refused("nobody".into()));
        }
        let path = format!("/find?who={who}");
        self.ask_for(reqwest::Method::GET, &path, session, None)
    }

    pub fn ask(&self, session: &str, id: &str) -> Result<Asked, Error> {
        let body = json!({ "id": id });
        let said = self.call(
            reqwest::Method::POST,
            "/requests",
            Some(session),
            Some(&body),
        )?;
        // 201: a new request; else theirs was there, and is accepted
        let friends = said.status() != reqwest::StatusCode::CREATED;
        Ok(if friends { Asked::Friends } else { Asked::Sent })
    }

    pub fn accept(&self, session: &str, id: &str) -> Result<(), Error> {
        self.put(&format!("/requests/{id}"), session, None)
    }

    /// Declines someone's request, or takes back the player's own.
    pub fn drop_request(&self, session: &str, id: &str) -> Result<(), Error> {
        self.delete(&format!("/requests/{id}"), session, None)
    }

    pub fn remove(&self, session: &str, id: &str) -> Result<(), Error> {
        self.delete(&format!("/friends/{id}"), session, None)
    }

    pub fn block(&self, session: &str, id: &str) -> Result<(), Error> {
        self.put(&format!("/blocks/{id}"), session, None)
    }

    pub fn unblock(&self, session: &str, id: &str) -> Result<(), Error> {
        self.delete(&format!("/blocks/{id}"), session, None)
    }

    pub fn blocked(&self, session: &str) -> Result<Vec<Person>, Error> {
        #[derive(Deserialize)]
        struct Blocked {
            blocked: Vec<Person>,
        }
        self.ask_for::<Blocked>(reqwest::Method::GET, "/blocks", session, None)
            .map(|list| list.blocked)
    }

    pub fn set_shows(&self, session: &str, shows: Shows) -> Result<(), Error> {
        self.put("/shows", session, Some(&json!(shows)))
    }

    pub fn set_status(&self, session: &str, status: Choice) -> Result<(), Error> {
        self.put("/status", session, Some(&json!({ "status": status })))
    }

    /// `(shop:id, name, minutes)` of the store games.
    pub fn put_games(&self, session: &str, games: &[(String, String, i64)]) -> Result<(), Error> {
        let games: Vec<Value> = games
            .iter()
            .map(|(game, title, minutes)| {
                json!({ "game": game, "title": title, "minutes": minutes })
            })
            .collect();
        self.put("/games", session, Some(&json!({ "games": games })))
    }

    pub fn tell(
        &self,
        session: &str,
        kind: &str,
        (game, title): &(String, String),
        detail: &str,
    ) -> Result<(), Error> {
        let body = json!({ "kind": kind, "game": game, "title": title, "detail": detail });
        self.call(
            reqwest::Method::POST,
            "/activity",
            Some(session),
            Some(&body),
        )
        .map(|_| ())
    }

    /// A PNG of [`PICTURE`] pixels a side.
    pub fn put_picture(&self, session: &str, png: Vec<u8>) -> Result<(), Error> {
        let sent = self
            .http
            .put(format!("{}/picture", self.address))
            .timeout(TIMEOUT)
            .bearer_auth(session)
            .body(png)
            .send();
        answered(sent).map(|_| ())
    }

    pub fn drop_picture(&self, session: &str) -> Result<(), Error> {
        self.delete("/picture", session, None)
    }

    pub fn picture(&self, session: &str, id: &str) -> Result<Vec<u8>, Error> {
        let path = format!("/pictures/{id}");
        let response = self.call(reqwest::Method::GET, &path, Some(session), None)?;
        let bytes = response.bytes().map_err(|_| Error::Offline)?;
        Ok(bytes.to_vec())
    }

    /// A new recovery code, for one that was lost; the old one stops
    /// working.
    pub fn new_code(&self, session: &str, name: &str, password: &str) -> Result<String, Error> {
        let code = new_recovery();
        self.put(
            "/recovery",
            session,
            Some(&json!({
                "key": key(name, password),
                "new_recovery": key(name, &plain_code(&code)),
            })),
        )?;
        Ok(code)
    }

    /// Erases the account and everything of it.
    pub fn erase(&self, session: &str, name: &str, password: &str) -> Result<(), Error> {
        self.delete("/me", session, Some(&json!({ "key": key(name, password) })))
    }

    pub fn overview(&self, session: &str) -> Result<Overview, Error> {
        self.call(reqwest::Method::GET, "/friends", Some(session), None)?
            .json()
            .map_err(|_| Error::Offline)
    }
}

/// What the player does, as friends may see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub away: bool,
    /// `steam:620` and its name.
    pub game: Option<(String, String)>,
}

impl Status {
    fn message(&self) -> String {
        let game = self
            .game
            .as_ref()
            .map(|(game, title)| json!({ "game": game, "title": title }));
        json!({ "what": "status", "away": self.away, "game": game }).to_string()
    }
}

/// How a library game is told to friends. One that came from its store is
/// named; the `others`, such as one from a download, only when the player
/// wants that, and by their Steam game: the server takes no other.
pub fn shown_game(game: &crate::library::Obj, others: bool) -> Option<(String, String)> {
    let text = |name: &str| game.get(name).and_then(Value::as_str).unwrap_or_default();
    let (shop, id, title) = (text("shop"), text("objectId"), text("title").trim());
    let named = |shop: &str, id: &str| {
        (!id.is_empty() && !title.is_empty()).then(|| (format!("{shop}:{id}"), title.to_string()))
    };
    if from_store(game) {
        return named(shop, id);
    }
    if !others {
        return None;
    }
    if shop == "steam" {
        return named(shop, id);
    }
    let linked = |name: &str| game.get("catalogueGame")?.get(name)?.as_str();
    match linked("shop") {
        Some("steam") => named("steam", linked("objectId")?),
        _ => None,
    }
}

fn from_store(game: &crate::library::Obj) -> bool {
    let text = |name: &str| game.get(name).and_then(Value::as_str).unwrap_or_default();
    let is = |name: &str| game.get(name).and_then(Value::as_bool) == Some(true);
    // downloaded here, wherever it was put
    let progress = game
        .get("download")
        .and_then(|d| d.get("progress")?.as_f64());
    match text("shop") {
        "steam" if is("downloadedHere") || progress == Some(1.0) => is("hasActiveSteamImport"),
        "steam" => {
            let path = text("executablePath").replace('\\', "/").to_lowercase();
            path.contains("/steamapps/common/")
        }
        "epic" => true,
        _ => false,
    }
}

/// What the live connection says.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// It is there (again): the list may be old.
    Connected,
    Lost,
    /// The server doesn't know this session any more.
    SignedOut,
    /// Friends or requests changed.
    List,
    Presence(String, Presence),
}

fn news(text: &str) -> Option<News> {
    let message: Value = serde_json::from_str(text).ok()?;
    match message.get("what")?.as_str()? {
        "list" => Some(News::List),
        "presence" => Some(News::Presence(
            message.get("id")?.as_str()?.to_string(),
            serde_json::from_value(message.get("presence")?.clone()).ok()?,
        )),
        _ => None,
    }
}

type Tell = Box<dyn Fn(News) + Send + Sync>;

/// The live connection. It comes back by itself.
pub struct Live {
    address: String,
    session: String,
    status: Mutex<Status>,
    /// Bumped at a new status, so the thread sends it once.
    said: AtomicU64,
    stopped: AtomicBool,
    again: AtomicBool,
    tell: Tell,
}

/// Why a connection ended.
enum Ended {
    Lost { was_there: bool },
    SignedOut,
}

impl Live {
    pub fn start(
        server: &Server,
        session: &str,
        status: Status,
        tell: impl Fn(News) + Send + Sync + 'static,
    ) -> Arc<Self> {
        let live = Arc::new(Live {
            address: format!("{}/live", server.address.replacen("http", "ws", 1)),
            session: session.to_string(),
            status: Mutex::new(status),
            said: AtomicU64::new(1),
            stopped: AtomicBool::new(false),
            again: AtomicBool::new(false),
            tell: Box::new(tell),
        });
        let thread = live.clone();
        let _ = std::thread::Builder::new()
            .name("friends-live".into())
            .spawn(move || thread.run());
        live
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    /// The network is back: no more waiting.
    pub fn reconnect_now(&self) {
        self.again.store(true, Ordering::SeqCst);
    }

    pub fn set_status(&self, status: Status) {
        let mut now = self.status.lock().unwrap_or_else(|e| e.into_inner());
        if *now != status {
            *now = status;
            self.said.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn news(&self, news: News) {
        if !self.is_stopped() {
            (self.tell)(news);
        }
    }

    fn run(&self) {
        let mut attempt = 0;
        while !self.is_stopped() {
            self.again.store(false, Ordering::SeqCst);
            match self.connect() {
                Ended::SignedOut => {
                    self.news(News::SignedOut);
                    return;
                }
                Ended::Lost { was_there } => {
                    self.news(News::Lost);
                    attempt = if was_there { 1 } else { attempt + 1 };
                }
            }
            let wait = Duration::from_millis(500 + full_jitter_delay(attempt, random()));
            let until = Instant::now() + wait;
            while Instant::now() < until && !self.is_stopped() && !self.again.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    fn connect(&self) -> Ended {
        let lost = Ended::Lost { was_there: false };
        let Ok(url) = reqwest::Url::parse(&self.address) else {
            return lost;
        };
        let stream = match open_stream(&url) {
            Ok(stream) => stream,
            Err(error) => {
                log::info!("[Friends] no connection: {error}");
                return lost;
            }
        };
        let Ok(mut request) = self.address.as_str().into_client_request() else {
            return lost;
        };
        if let Ok(value) = format!("Bearer {}", self.session).parse() {
            request.headers_mut().insert("Authorization", value);
        }
        let mut socket = match tungstenite::client::client(request, stream) {
            Ok((socket, _)) => socket,
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response)))
                if response.status().as_u16() == 401 =>
            {
                return Ended::SignedOut;
            }
            Err(error) => {
                log::info!("[Friends] no connection: {error}");
                return lost;
            }
        };
        let _ = socket.get_ref().tcp().set_read_timeout(Some(POLL));
        self.news(News::Connected);
        let mut told = 0;
        let mut answered = true;
        let mut next = Instant::now() + HEARTBEAT;
        let ended = loop {
            if self.is_stopped() || self.again.load(Ordering::SeqCst) {
                let _ = socket.close(None);
                let _ = socket.flush();
                break Ended::Lost { was_there: true };
            }
            let said = self.said.load(Ordering::SeqCst);
            if said != told {
                told = said;
                let message = self
                    .status
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .message();
                if socket.send(Message::text(message)).is_err() {
                    break Ended::Lost { was_there: true };
                }
            }
            if Instant::now() >= next {
                next = Instant::now() + HEARTBEAT;
                if !std::mem::take(&mut answered) || socket.send(Message::text("ping")).is_err() {
                    break Ended::Lost { was_there: true };
                }
            }
            match socket.read() {
                Ok(Message::Text(text)) => {
                    answered = true;
                    if let Some(news) = news(text.as_str()) {
                        self.news(news);
                    }
                }
                Ok(Message::Close(frame)) => {
                    let _ = socket.flush();
                    // 4001: signed out there
                    let out = frame.is_some_and(|frame| u16::from(frame.code) == 4001);
                    break if out {
                        Ended::SignedOut
                    } else {
                        Ended::Lost { was_there: true }
                    };
                }
                Ok(_) => answered = true,
                Err(error) if is_timeout(&error) => {}
                Err(_) => break Ended::Lost { was_there: true },
            }
        };
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn friend(name: &str, state: State, seen: Option<i64>) -> Friend {
        Friend {
            id: name.into(),
            name: name.into(),
            picture: String::new(),
            presence: Presence {
                state,
                game: None,
                busy: false,
                seen,
            },
        }
    }

    #[test]
    fn friends_lie_in_their_groups() {
        let all = [
            friend("zoe", State::Online, None),
            friend("Omar", State::Playing, None),
            friend("Ann", State::Away, None),
            friend("Old", State::Offline, Some(1)),
            friend("New", State::Offline, Some(9)),
        ];
        let names = |search: &str| -> Vec<(Group, Vec<&str>)> {
            grouped(&all, search)
                .into_iter()
                .map(|(group, some)| (group, some.iter().map(|f| f.name.as_str()).collect()))
                .collect()
        };
        assert_eq!(
            names(""),
            [
                (Group::Playing, vec!["Omar"]),
                (Group::Online, vec!["Ann", "zoe"]),
                (Group::Offline, vec!["New", "Old"]),
            ]
        );
        assert_eq!(names(" OMA "), [(Group::Playing, vec!["Omar"])]);
        assert!(names("nobody").is_empty());
    }

    #[test]
    fn only_a_stores_game_is_named() {
        let game = |shop: &str, path: &str| {
            let game = json!({
                "shop": shop, "objectId": "620", "title": "Portal 2", "executablePath": path,
            });
            shown_game(game.as_object().unwrap(), false)
        };
        let shown = Some(("steam:620".to_string(), "Portal 2".to_string()));
        assert_eq!(
            game("steam", r"D:\Steam\steamapps\common\Portal 2\p.exe"),
            shown
        );
        assert_eq!(game("steam", r"D:\Downloads\Portal 2\p.exe"), None);
        assert_eq!(game("steam", ""), None);
        assert_eq!(game("custom", r"D:\Steam\steamapps\common\x.exe"), None);
        // a download that was put in Steam's folder
        let inside = json!({
            "shop": "steam", "objectId": "620", "title": "Portal 2", "downloadedHere": true,
            "executablePath": r"D:\Steam\steamapps\common\Portal 2 (2)\p.exe",
        });
        assert_eq!(shown_game(inside.as_object().unwrap(), false), None);
        // its download is still in the list
        let mut listed = inside.as_object().unwrap().clone();
        listed.remove("downloadedHere");
        listed.insert("download".into(), json!({"progress": 1}));
        assert_eq!(shown_game(&listed, false), None);
        // the player lets friends see them
        assert_eq!(shown_game(&listed, true), shown);
        let own = |linked: Value| {
            let game = json!({
                "shop": "custom", "objectId": "a", "title": "Portal 2", "catalogueGame": linked,
            });
            shown_game(game.as_object().unwrap(), true)
        };
        assert_eq!(own(json!({"shop": "steam", "objectId": "620"})), shown);
        assert_eq!(own(Value::Null), None);
    }

    #[test]
    fn hours_are_news_once() {
        assert_eq!(milestone(9 * 60, 10 * 60), Some(10));
        assert_eq!(milestone(10 * 60, 11 * 60), None);
        assert_eq!(milestone(0, 60 * 60), Some(50));
    }

    #[test]
    fn a_password_never_leaves_as_it_is() {
        let sent = key("Haruo", "a long password");
        assert_eq!(sent.len(), 64);
        assert_eq!(sent, key("haruo", "a long password"));
        assert_ne!(sent, key("Sam", "a long password"));
    }

    #[test]
    fn weak_passwords_are_told() {
        assert_eq!(weakness("Haruo", "short"), Some(Weak::Short));
        assert_eq!(weakness("Haruo", "password123"), Some(Weak::Common));
        assert_eq!(weakness("Haruo", "haruoharuo1"), Some(Weak::Common));
        assert_eq!(weakness("Haruo", "aaaaaaaaaaaa"), Some(Weak::Common));
        assert_eq!(weakness("Haruo", "blue kite over sea"), None);
    }

    #[test]
    fn recovery_codes_are_read_as_typed() {
        let code = new_recovery();
        assert_eq!(code.len(), 24);
        assert_ne!(code, new_recovery());
        assert_eq!(plain_code(&code.to_lowercase()), plain_code(&code));
        assert_eq!(plain_code(" ab-c2 "), "ABC2");
    }

    #[test]
    fn names_are_plain() {
        assert!(name_is_fine("Haruo-4") && name_is_fine("abc"));
        for bad in ["ab", "-abc", "a b c", "名前です", &"a".repeat(21)] {
            assert!(!name_is_fine(bad), "{bad}");
        }
    }

    #[test]
    fn news_is_read() {
        let text = r#"{"what":"presence","id":"x","presence":{"state":"playing","game":{"game":"steam:1","title":"A","since":5}}}"#;
        let Some(News::Presence(id, presence)) = news(text) else {
            panic!("not read");
        };
        assert_eq!((id.as_str(), presence.state), ("x", State::Playing));
        assert_eq!(presence.game.unwrap().since, 5);
        assert_eq!(news(r#"{"what":"list"}"#), Some(News::List));
        assert_eq!(news("pong"), None);
    }
}
