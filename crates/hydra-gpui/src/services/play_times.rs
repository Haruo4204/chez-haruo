//! How long games take, looked up online and kept for a while.
//!
//! IGDB's completion times when the user gave a key, else (and when IGDB has
//! none) what Steam's players have played. One lookup runs at a time: a game
//! opened twice is asked for once, and SteamSpy's one request a second holds.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use hydra_db::{Db, keys};
use hydra_store::times::{self, Completion, Error, Igdb, Key};
use serde_json::{Map, Value, json};

use super::prefs;

/// The switch in Settings; on unless turned off.
pub const PREF: &str = "lookUpPlayTimes";
const CLIENT_ID: &str = "igdbClientId";
const CLIENT_SECRET: &str = "igdbClientSecret";

const DAY: i64 = 86_400_000;
const FRESH_COMPLETION: i64 = 30 * DAY;
const FRESH_MEDIAN: i64 = 7 * DAY;
/// "Not known" is asked again sooner: new games get their times later.
const FRESH_NOTHING: i64 = 3 * DAY;
const STEAMSPY_GAP: Duration = Duration::from_millis(1100);

/// The game to look up, taken on the UI thread.
#[derive(Clone)]
pub struct Game {
    /// The cache's key.
    pub record: String,
    pub steam: Option<u64>,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub completion: Option<Completion>,
    /// Hours half of the players on Steam have passed.
    pub median: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Found(Found),
    /// Turned off in Settings.
    Off,
    /// No answer; what was known before, if anything, comes as `Found`.
    Unreachable,
    /// IGDB refused the key and nothing else is known.
    KeyRefused,
}

struct Session {
    igdb: Option<Igdb>,
    steamspy: Option<Instant>,
}

static SESSION: Mutex<Session> = Mutex::new(Session {
    igdb: None,
    steamspy: None,
});

pub fn enabled(prefs: &Map<String, Value>) -> bool {
    prefs.get(PREF).and_then(Value::as_bool) != Some(false)
}

/// The user's IGDB key; the secret is kept encrypted for this Windows user.
pub fn key(prefs: &Map<String, Value>) -> Option<Key> {
    let client_id = prefs.get(CLIENT_ID)?.as_str()?.to_string();
    let secret = prefs.get(CLIENT_SECRET)?;
    let client_secret = hydra_safe_storage::open(
        secret.get("value")?.as_str()?,
        secret.get("encrypted").and_then(Value::as_bool) == Some(true),
    )?;
    (!client_id.is_empty() && !client_secret.is_empty()).then_some(Key {
        client_id,
        client_secret,
    })
}

/// The preferences that keep `key`, or forget it.
pub fn key_patch(key: Option<&Key>) -> Result<Map<String, Value>, hydra_safe_storage::Error> {
    let (id, secret) = match key {
        Some(key) => {
            let (value, encrypted) = hydra_safe_storage::seal(&key.client_secret)?;
            (
                json!(key.client_id),
                json!({ "value": value, "encrypted": encrypted }),
            )
        }
        None => (Value::Null, Value::Null),
    };
    Ok(Map::from_iter([
        (CLIENT_ID.to_string(), id),
        (CLIENT_SECRET.to_string(), secret),
    ]))
}

/// Whether Twitch takes the key. Blocking.
pub fn check(key: &Key) -> Result<(), Error> {
    let igdb = Igdb::sign_in(&hydra_store::http_client(), key)?;
    if let Ok(mut session) = SESSION.lock() {
        session.igdb = Some(igdb);
    }
    Ok(())
}

fn fresh(part: Option<&Value>, now: i64, known: i64) -> bool {
    let Some(part) = part else { return false };
    let at = part.get("at").and_then(Value::as_i64).unwrap_or(0);
    let span = if part.get("none").is_some() {
        FRESH_NOTHING
    } else {
        known
    };
    // a clock set back doesn't keep an answer for years
    (0..span).contains(&(now - at))
}

fn read(record: &Value) -> Found {
    let igdb = record.get("igdb");
    let hours: [Option<f64>; 3] = std::array::from_fn(|i| {
        igdb.and_then(|part| part.pointer(&format!("/hours/{i}")))
            .and_then(Value::as_f64)
    });
    Found {
        completion: hours.iter().any(Option::is_some).then(|| Completion {
            hours,
            reports: igdb
                .and_then(|part| part.get("reports"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
        }),
        median: record.pointer("/steam/median").and_then(Value::as_f64),
    }
}

/// Looks the game up. Blocking: call from a worker.
pub fn look_up(db: &Db, game: &Game, prefs: &Map<String, Value>) -> Answer {
    if !enabled(prefs) {
        return Answer::Off;
    }
    let Ok(mut session) = SESSION.lock() else {
        return Answer::Unreachable;
    };
    let client = hydra_store::http_client();
    let now = chrono::Utc::now().timestamp_millis();
    let mut record = db
        .get_in::<Value>(keys::PLAY_TIMES_CACHE, &game.record)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let mut failed = None;

    if let Some(key) = key(prefs)
        && !fresh(record.get("igdb"), now, FRESH_COMPLETION)
    {
        match completion(&mut session, &client, &key, game) {
            Ok(Some(found)) => {
                record["igdb"] =
                    json!({ "at": now, "hours": found.hours, "reports": found.reports })
            }
            Ok(None) => record["igdb"] = json!({ "at": now, "none": true }),
            Err(error) => failed = Some(error),
        }
    }
    if read(&record).completion.is_none()
        && let Some(app) = game.steam
        && !fresh(record.get("steam"), now, FRESH_MEDIAN)
    {
        if let Some(wait) = session
            .steamspy
            .and_then(|last| STEAMSPY_GAP.checked_sub(last.elapsed()))
        {
            std::thread::sleep(wait);
        }
        session.steamspy = Some(Instant::now());
        match times::steam_median(&client, app) {
            Ok(Some(hours)) => record["steam"] = json!({ "at": now, "median": hours }),
            Ok(None) => record["steam"] = json!({ "at": now, "none": true }),
            Err(error) => failed = failed.or(Some(error)),
        }
    }
    if record.as_object().is_some_and(|record| !record.is_empty())
        && let Err(error) = db.put_in(keys::PLAY_TIMES_CACHE, &game.record, &record)
    {
        log::warn!("[PlayTimes] Couldn't keep the times: {error}");
    }
    let found = read(&record);
    match failed {
        Some(error) if found == Found::default() => {
            log::warn!("[PlayTimes] {}: {error:?}", game.record);
            match error {
                Error::Key => Answer::KeyRefused,
                Error::Unreachable => Answer::Unreachable,
            }
        }
        _ => Answer::Found(found),
    }
}

fn completion(
    session: &mut Session,
    client: &reqwest::blocking::Client,
    key: &Key,
    game: &Game,
) -> Result<Option<Completion>, Error> {
    let mut signed_in_now = false;
    if !session.igdb.as_ref().is_some_and(|igdb| igdb.serves(key)) {
        session.igdb = Some(Igdb::sign_in(client, key)?);
        signed_in_now = true;
    }
    let igdb = session.igdb.as_mut().ok_or(Error::Unreachable)?;
    match igdb.completion(game.steam, &game.title) {
        // the token ended early: once more with a new one
        Err(Error::Key) if !signed_in_now => {
            let mut igdb = Igdb::sign_in(client, key)?;
            let found = igdb.completion(game.steam, &game.title);
            session.igdb = Some(igdb);
            found
        }
        found => found,
    }
}

/// [`look_up`] on a thread of its own.
pub fn fetch(db: std::sync::Arc<Db>, game: Game, done: impl FnOnce(Answer) + Send + 'static) {
    let prefs = prefs::get();
    std::thread::spawn(move || done(look_up(&db, &game, &prefs)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_grow_old() {
        let now = 100 * DAY;
        let part = |days: i64, none: bool| {
            let mut part = json!({ "at": now - days * DAY });
            if none {
                part["none"] = json!(true);
            }
            part
        };
        assert!(fresh(Some(&part(6, false)), now, FRESH_MEDIAN));
        assert!(!fresh(Some(&part(8, false)), now, FRESH_MEDIAN));
        assert!(!fresh(Some(&part(4, true)), now, FRESH_COMPLETION));
        assert!(!fresh(Some(&part(-1, false)), now, FRESH_MEDIAN));
        assert!(!fresh(None, now, FRESH_MEDIAN));
    }

    #[test]
    fn a_kept_answer_reads_back() {
        let hours = [Some(8.5), None, Some(22.0)];
        let record = json!({ "igdb": { "at": 1, "hours": hours, "reports": 4 } });
        let found = read(&record);
        assert_eq!(found.completion.unwrap().hours, hours);
        assert_eq!(found.median, None);
        assert_eq!(read(&json!({ "igdb": { "none": true } })), Found::default());
        assert_eq!(
            read(&json!({ "igdb": "odd", "steam": 3 })),
            Found::default()
        );
    }

    #[test]
    fn the_secret_is_not_kept_as_typed() {
        hydra_safe_storage::use_test_keys();
        let typed = Key {
            client_id: "abc".into(),
            client_secret: "s3cret".into(),
        };
        let kept = key_patch(Some(&typed)).unwrap();
        if hydra_safe_storage::is_encryption_available() {
            assert!(!json!(kept).to_string().contains("s3cret"));
        }
        assert_eq!(key(&kept).unwrap().client_secret, "s3cret");
        assert!(key(&key_patch(None).unwrap()).is_none());
    }
}
