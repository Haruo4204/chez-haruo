//! How long a game takes.
//!
//! - [`igdb`]: IGDB's completion times (main story, with extras, everything),
//!   an official API that needs the user's own free Twitch key.
//! - [`steam_median`]: what its players on Steam have played so far, from
//!   SteamSpy, without a key. This is not a completion time and is never
//!   shown as one.
//!
//! HowLongToBeat isn't read: its terms forbid automated access.

use std::io::Read;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::Value;

const TOKEN_URL: &str = "https://id.twitch.tv/oauth2/token";
const IGDB_URL: &str = "https://api.igdb.com/v4";
const STEAMSPY_URL: &str = "https://steamspy.com/api.php";
/// Four requests a second are allowed.
const IGDB_GAP: Duration = Duration::from_millis(260);
const MAX_BODY: u64 = 2 * 1024 * 1024;
const MAX_HOURS: f64 = 10_000.0;
/// IGDB's number for Steam among the stores.
const STEAM: u32 = 1;
/// IGDB's types of a game that stands alone: main game, standalone
/// expansion, remake, remaster, expanded game, port.
const STANDALONE: [u64; 6] = [0, 4, 8, 9, 10, 11];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The Twitch key was refused.
    Key,
    /// No answer, a server error or too many requests: worth another try.
    Unreachable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    /// Hours: main story, main story and extras, everything.
    pub hours: [Option<f64>; 3],
    /// How many players' reports these are averages of.
    pub reports: u64,
}

pub struct Key {
    pub client_id: String,
    pub client_secret: String,
}

fn escaped(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn send(request: RequestBuilder, signing_in: bool) -> Result<Value, Error> {
    let answer = request.send().map_err(|_| Error::Unreachable)?;
    match answer.status() {
        status if status.is_success() => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(Error::Key),
        // Twitch's answer to an unknown client id; elsewhere it is about the
        // question asked, not the key
        StatusCode::BAD_REQUEST if signing_in => return Err(Error::Key),
        _ => return Err(Error::Unreachable),
    }
    let mut body = Vec::new();
    answer
        .take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|_| Error::Unreachable)?;
    serde_json::from_slice(&body).map_err(|_| Error::Unreachable)
}

/// A signed-in IGDB session. The token lasts for weeks; one is asked for per
/// run of the app.
pub struct Igdb {
    client: Client,
    client_id: String,
    token: String,
    expires: Instant,
    last: Option<Instant>,
    url: String,
}

impl Igdb {
    pub fn sign_in(client: &Client, key: &Key) -> Result<Self, Error> {
        Self::sign_in_at(client, key, TOKEN_URL, IGDB_URL)
    }

    fn sign_in_at(client: &Client, key: &Key, token_url: &str, url: &str) -> Result<Self, Error> {
        // the secret goes in the body: an address ends up in logs
        let form = format!(
            "client_id={}&client_secret={}&grant_type=client_credentials",
            escaped(&key.client_id),
            escaped(&key.client_secret)
        );
        let request = client
            .post(token_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form);
        let answer = send(request, true)?;
        let token = answer
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or(Error::Unreachable)?;
        let seconds = answer.get("expires_in").and_then(Value::as_u64);
        Ok(Igdb {
            client: client.clone(),
            client_id: key.client_id.clone(),
            token: token.to_string(),
            expires: Instant::now()
                + Duration::from_secs(seconds.unwrap_or(3600).clamp(60, 30 * 86_400) - 30),
            last: None,
            url: url.to_string(),
        })
    }

    /// Still good for this key.
    pub fn serves(&self, key: &Key) -> bool {
        self.client_id == key.client_id && Instant::now() < self.expires
    }

    fn ask(&mut self, endpoint: &str, query: String) -> Result<Vec<Value>, Error> {
        if let Some(wait) = self
            .last
            .and_then(|last| IGDB_GAP.checked_sub(last.elapsed()))
        {
            std::thread::sleep(wait);
        }
        self.last = Some(Instant::now());
        let request = self
            .client
            .post(format!("{}/{endpoint}", self.url))
            .header("Client-ID", &self.client_id)
            .bearer_auth(&self.token)
            .header("Accept", "application/json")
            .body(query);
        Ok(send(request, false)?
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    /// The completion times of a game: by its Steam number when it has one,
    /// else by its exact name when only one game has it. `None` when IGDB
    /// doesn't know the game or has no times for it.
    pub fn completion(
        &mut self,
        steam: Option<u64>,
        title: &str,
    ) -> Result<Option<Completion>, Error> {
        let games = match steam {
            Some(app) => steam_games(&self.ask(
                "external_games",
                format!(
                    "fields game.id,game.version_parent; \
                     where uid = \"{app}\" & external_game_source = {STEAM}; limit 10;"
                ),
            )?),
            None => match quoted(title) {
                Some(name) => named_game(
                    &self.ask(
                        "games",
                        format!(
                            "fields name,game_type,version_parent; \
                             where name ~ \"{name}\"; limit 50;"
                        ),
                    )?,
                    title,
                )
                .into_iter()
                .collect(),
                None => Vec::new(),
            },
        };
        if games.is_empty() {
            return Ok(None);
        }
        let ids: Vec<String> = games.iter().map(u64::to_string).collect();
        let times = self.ask(
            "game_time_to_beats",
            format!(
                "fields game_id,hastily,normally,completely,count; \
                 where game_id = ({}); limit 50;",
                ids.join(",")
            ),
        )?;
        Ok(first_completion(&times, &games))
    }
}

/// The game itself, then the one it is an edition of.
fn steam_games(rows: &[Value]) -> Vec<u64> {
    let of = |pointer: &str| {
        rows.iter()
            .filter_map(|row| row.pointer(pointer).and_then(Value::as_u64))
            .collect::<Vec<_>>()
    };
    let mut games = of("/game/id");
    games.extend(of("/game/version_parent"));
    let mut seen = std::collections::HashSet::new();
    games.retain(|id| seen.insert(*id));
    games
}

/// Letters and digits only, so "Portal™ 2" and "Portal 2" are one name while
/// "Portal" and "Portal 2" are not.
fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The title inside an IGDB query's quotes.
fn quoted(title: &str) -> Option<String> {
    let title: String = title
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '™' | '®' | '©'))
        .collect();
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return None;
    }
    Some(title.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The one standalone game with this name. Two games that share a name can't
/// be told apart here, so neither is picked.
fn named_game(rows: &[Value], title: &str) -> Option<u64> {
    let wanted = plain(title);
    let mut found = rows.iter().filter(|row| {
        let kind = row.get("game_type").and_then(Value::as_u64).unwrap_or(0);
        !wanted.is_empty()
            && row.get("version_parent").is_none_or(Value::is_null)
            && STANDALONE.contains(&kind)
            && row
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| plain(name) == wanted)
    });
    let one = found.next()?.get("id")?.as_u64()?;
    found.next().is_none().then_some(one)
}

fn first_completion(rows: &[Value], games: &[u64]) -> Option<Completion> {
    games.iter().find_map(|game| {
        let row = rows
            .iter()
            .find(|row| row.get("game_id").and_then(Value::as_u64) == Some(*game))?;
        let hours = ["hastily", "normally", "completely"].map(|key| {
            let hours = row.get(key)?.as_f64()? / 3600.0;
            (hours > 0.0 && hours <= MAX_HOURS).then_some(hours)
        });
        hours.iter().any(Option::is_some).then(|| Completion {
            hours,
            reports: row.get("count").and_then(Value::as_u64).unwrap_or(0),
        })
    })
}

/// The hours half of the game's players on Steam have passed. `None` when
/// SteamSpy doesn't know. At most one request a second, and the data changes
/// once a day: the caller keeps both.
pub fn steam_median(client: &Client, app: u64) -> Result<Option<f64>, Error> {
    let url = format!("{STEAMSPY_URL}?request=appdetails&appid={app}");
    let answer = send(client.get(url), false)
        // there is no key to refuse here
        .map_err(|_| Error::Unreachable)?;
    Ok(median(&answer, app))
}

fn median(answer: &Value, app: u64) -> Option<f64> {
    if answer.get("appid").and_then(Value::as_u64) != Some(app) {
        return None;
    }
    let hours = answer.get("median_forever")?.as_f64()? / 60.0;
    (hours > 0.0 && hours <= MAX_HOURS).then_some(hours)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn a_name_picks_one_standalone_game() {
        let rows = [
            json!({ "id": 1, "name": "Portal 2", "game_type": 0 }),
            json!({ "id": 2, "name": "Portal", "game_type": 0 }),
            json!({ "id": 3, "name": "Portal 2", "game_type": 1 }),
            json!({ "id": 4, "name": "Portal 2", "game_type": 0, "version_parent": 1 }),
        ];
        assert_eq!(named_game(&rows, "Portal™ 2"), Some(1));
        assert_eq!(named_game(&rows, "Portal"), Some(2));
        assert_eq!(named_game(&rows, "Portal 3"), None);
        assert_eq!(named_game(&rows, "™"), None);
    }

    #[test]
    fn two_games_with_one_name_are_not_guessed() {
        let rows = [
            json!({ "id": 1, "name": "Prey", "game_type": 0 }),
            json!({ "id": 2, "name": "Prey", "game_type": 0 }),
        ];
        assert_eq!(named_game(&rows, "Prey"), None);
    }

    #[test]
    fn a_title_cannot_leave_its_quotes() {
        assert_eq!(quoted(r#"a"; limit 1;"#).unwrap(), r#"a\"; limit 1;"#);
        assert_eq!(quoted(r"a\").unwrap(), r"a\\");
        assert_eq!(quoted(" \n"), None);
    }

    #[test]
    fn an_edition_falls_back_to_its_game() {
        let games = steam_games(&[json!({ "game": { "id": 7, "version_parent": 3 } })]);
        assert_eq!(games, [7, 3]);
        let rows = [
            json!({ "game_id": 3, "hastily": 36000, "completely": 90000, "count": 12 }),
            json!({ "game_id": 7, "hastily": 0, "count": 1 }),
        ];
        let times = first_completion(&rows, &games).unwrap();
        assert_eq!(times.hours, [Some(10.0), None, Some(25.0)]);
        assert_eq!(times.reports, 12);
        assert_eq!(first_completion(&rows, &[9]), None);
    }

    #[test]
    fn steamspy_must_answer_for_the_same_game() {
        let answer = json!({ "appid": 620, "median_forever": 500 });
        assert_eq!(median(&answer, 620).map(f64::round), Some(8.0));
        assert_eq!(median(&answer, 400), None);
        assert_eq!(median(&json!({ "appid": 1, "median_forever": 0 }), 1), None);
        assert_eq!(median(&json!([]), 1), None);
    }

    /// Answers each request in turn; returns the address and what was sent.
    fn server(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let (mut text, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    text += &line;
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).unwrap();
                text += &String::from_utf8(sent).unwrap();
                seen.push(text);
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            seen
        });
        (url, requests)
    }

    fn key() -> Key {
        Key {
            client_id: "id".into(),
            client_secret: "hidden".into(),
        }
    }

    #[test]
    fn signs_in_and_asks_by_the_steam_number() {
        crate::init_tls();
        let (url, requests) = server(vec![
            (200, r#"{"access_token":"t0ken","expires_in":5000}"#),
            (200, r#"[{"id":1,"game":{"id":72}}]"#),
            (
                200,
                r#"[{"game_id":72,"hastily":30600,"normally":50400,"count":40}]"#,
            ),
        ]);
        let mut igdb =
            Igdb::sign_in_at(&Client::new(), &key(), &format!("{url}/token"), &url).unwrap();
        assert!(igdb.serves(&key()));
        let times = igdb.completion(Some(620), "Portal 2").unwrap().unwrap();
        assert_eq!(times.hours, [Some(8.5), Some(14.0), None]);
        let requests = requests.join().unwrap();
        let first_line = requests[0].lines().next().unwrap();
        assert!(!first_line.contains("hidden"), "{first_line}");
        assert!(requests[1].contains("uid = \"620\""));
        assert!(requests[1].to_lowercase().contains("bearer t0ken"));
        assert!(requests[2].contains("game_id = (72)"));
    }

    #[test]
    fn a_refused_question_is_not_a_refused_key() {
        crate::init_tls();
        let (url, _requests) = server(vec![(200, r#"{"access_token":"t"}"#), (400, "[]")]);
        let mut igdb = Igdb::sign_in_at(&Client::new(), &key(), &url, &url).unwrap();
        assert_eq!(igdb.completion(Some(1), "A"), Err(Error::Unreachable));
    }

    #[test]
    fn a_refused_key_is_not_a_missing_network() {
        crate::init_tls();
        let sign_in = |status| {
            let (url, _requests) = server(vec![(status, "{}")]);
            Igdb::sign_in_at(&Client::new(), &key(), &url, &url).err()
        };
        assert_eq!(sign_in(403), Some(Error::Key));
        assert_eq!(sign_in(400), Some(Error::Key));
        assert_eq!(sign_in(503), Some(Error::Unreachable));
        assert_eq!(sign_in(429), Some(Error::Unreachable));
    }

    /// `cargo test -p hydra-store -- --ignored steamspy`
    #[test]
    #[ignore = "asks the real SteamSpy"]
    fn steamspy_knows_real_games() {
        crate::init_tls();
        for app in [620, 391540] {
            assert!(steam_median(&crate::http_client(), app).unwrap().is_some());
            std::thread::sleep(Duration::from_millis(1100));
        }
    }
}
