//! The user's download sources. Everything stays on this computer: the source
//! is downloaded from the URL the user added, its downloads are matched here
//! against the catalogue's titles, and the result is kept in
//! `download-sources`, next to the database:
//!
//! - `<source>.feed`: the source as it was downloaded
//! - `<source>.index`: its downloads by game ([`IndexFile`])
//! - `titles` and `titles.json`: the catalogue's titles and their version
//!
//! Without the online services there are no catalogue titles: [`local`] indexes
//! a source by its own titles and matches them to a game when it is opened.
//!
//! The source records (name, URL, status) are in the database. No URL, name or
//! link of a source is sent to the API.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, SystemTime};

use hydra_db::{Db, keys};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::HydraApi;
use crate::config::ONLINE_SERVICES;
use crate::library_actions::now_iso;

mod catalogue;
pub mod feed;
mod fetch;
mod index_file;
mod local;
mod matcher;
pub mod new_options;
mod segments;
mod titles;

use catalogue::{Catalogue, GameId};
use feed::{Download, Feed};
use fetch::{FetchError, Fetched};
use index_file::IndexFile;
use matcher::Matcher;

/// Raise this when matching changes, so that every source is matched again.
const INDEX_VERSION: u32 = 3;
/// The titles are about 3.5 MB and change most days.
const TITLES_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const PARALLEL_FETCHES: usize = 4;
/// Matching leaves processor time for the rest of the computer.
const MATCHING_CORES_DIVISOR: usize = 2;

/// What an index was made from; another value makes it again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Inputs {
    version: u32,
    titles: String,
    feed: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Titles {
    tag: String,
    /// The pages of Epic ids that are not page ids.
    epic_pages: HashMap<String, (String, String)>,
}

#[derive(Default)]
struct Loaded {
    /// By source id.
    indexes: HashMap<String, Arc<IndexFile>>,
    titles: Titles,
}

struct Store {
    folder: PathBuf,
    loaded: RwLock<Loaded>,
    /// One refresh matches at a time.
    matching: Mutex<()>,
}

#[derive(Debug, PartialEq)]
pub enum AddError {
    AlreadyAdded,
    BadUrl,
    Failed(Problem),
}

/// Why a source can't be used, as the user is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// No answer: the computer or the host can be offline.
    Unreachable,
    /// The host has no file at the address.
    Missing,
    /// The file isn't a download source.
    NotASource,
    /// A source without a usable download.
    Empty,
    /// This PC couldn't store it.
    Storage,
}

impl Problem {
    pub fn key(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Missing => "missing",
            Self::NotASource => "not_a_source",
            Self::Empty => "empty",
            Self::Storage => "storage",
        }
    }
}

impl From<&FetchError> for Problem {
    fn from(error: &FetchError) -> Self {
        match error {
            FetchError::Unreachable(_) => Self::Unreachable,
            FetchError::Missing(_) => Self::Missing,
            FetchError::Invalid(_) => Self::NotASource,
        }
    }
}

/// A stored source's id.
pub fn id_of(source: &Value) -> String {
    match source.get("id") {
        Some(Value::String(id)) => id.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn text<'a>(source: &'a Value, key: &str) -> &'a str {
    source.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether a source is waiting for its first or next index.
pub fn is_pending(source: &Value) -> bool {
    matches!(text(source, "status"), "PENDING_MATCHING" | "MATCHING")
}

/// Whether the user left a source on.
pub fn is_enabled(source: &Value) -> bool {
    source.get("enabled").and_then(Value::as_bool) != Some(false)
}

/// The user's name for a source, else its own.
pub fn name_of(source: &Value) -> &str {
    match text(source, "customName") {
        "" => text(source, "name"),
        name => name,
    }
}

/// The stored sources, newest first.
pub fn stored(db: &Db) -> Vec<Value> {
    let mut sources: Vec<Value> = db.values(keys::DOWNLOAD_SOURCES).unwrap_or_default();
    sources.sort_by(|a, b| text(b, "createdAt").cmp(text(a, "createdAt")));
    sources
}

fn set_status(db: &Db, id: &str, status: &str) {
    update(db, id, &json!({ "status": status }));
}

/// Merges `fields` into a source; one that was removed stays removed.
fn update(db: &Db, id: &str, fields: &Value) {
    let result = db.update_in(keys::DOWNLOAD_SOURCES, id, |source| {
        if let (Some(source), Some(fields)) = (source.as_object_mut(), fields.as_object()) {
            source.extend(fields.clone());
        }
    });
    if let Err(error) = result {
        log::error!("[download-sources] store {id}: {error}");
    }
}

impl Store {
    fn of(db: &Db) -> &'static Self {
        static STORE: OnceLock<Store> = OnceLock::new();
        STORE.get_or_init(|| {
            let folder = db.path().with_file_name("download-sources");
            if let Err(error) = std::fs::create_dir_all(&folder) {
                log::error!("[download-sources] create {}: {error}", folder.display());
            }
            let store = Self {
                loaded: RwLock::new(Loaded::default()),
                matching: Mutex::new(()),
                folder,
            };
            store.delete_parts();
            store.load(db);
            store
        })
    }

    /// Downloads that a closed app left unfinished.
    fn delete_parts(&self) {
        for entry in std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "part")
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn load(&self, db: &Db) {
        let mut loaded = Loaded::default();
        for (id, _) in db
            .entries::<Value>(keys::DOWNLOAD_SOURCES)
            .unwrap_or_default()
        {
            match IndexFile::open(&self.index_path(&id)) {
                Ok(index) => {
                    loaded.indexes.insert(id, Arc::new(index));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => log::error!("[download-sources] open the index of {id}: {error}"),
            }
        }
        if let Ok(text) = std::fs::read(self.folder.join("titles.json")) {
            loaded.titles = serde_json::from_slice(&text).unwrap_or_default();
        }
        *self.write() = loaded;
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Loaded> {
        self.loaded.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Loaded> {
        self.loaded.write().unwrap_or_else(|e| e.into_inner())
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.matching.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Source ids are letters and digits; anything else must not reach a path.
    fn path(&self, id: &str, extension: &str) -> PathBuf {
        let name: String = id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.folder.join(format!("{name}.{extension}"))
    }

    fn feed_path(&self, id: &str) -> PathBuf {
        self.path(id, "feed")
    }

    fn index_path(&self, id: &str) -> PathBuf {
        self.path(id, "index")
    }

    fn index(&self, id: &str) -> Option<Arc<IndexFile>> {
        self.read().indexes.get(id).cloned()
    }

    /// The key a game's downloads are stored under.
    fn game_key(&self, shop: &str, object_id: &str) -> String {
        if shop == "epic"
            && let Some((shop, object_id)) = self.read().titles.epic_pages.get(object_id)
        {
            return format!("{shop}:{object_id}");
        }
        format!("{shop}:{object_id}")
    }

    /// A game's downloads in the sources that are on: the source's id and
    /// name, and the download.
    fn downloads(
        &self,
        db: &Db,
        shop: &str,
        object_id: &str,
        title: &str,
    ) -> Vec<(String, String, Value)> {
        let mut sources = stored(db);
        sources.retain(is_enabled);
        // not under the lock: matching must not hold up a refresh
        let found: Vec<(Value, Arc<IndexFile>)> = sources
            .into_iter()
            .filter_map(|source| Some((self.index(&id_of(&source))?, source)))
            .map(|(index, source)| (source, index))
            .collect();
        let keys = if ONLINE_SERVICES {
            vec![vec![self.game_key(shop, object_id)]; found.len()]
        } else {
            let indexes: Vec<&IndexFile> = found.iter().map(|(_, index)| &**index).collect();
            local::keys_of(&indexes, shop, object_id, title)
        };
        found
            .iter()
            .zip(keys)
            .flat_map(|((source, index), keys)| {
                keys.into_iter()
                    .flat_map(|key| index.downloads(&key))
                    .map(|download| (id_of(source), name_of(source).to_string(), download))
            })
            .collect()
    }

    /// Asks for the catalogue's titles when they are older than `max_age`.
    /// The known ones are used while the API cannot be reached.
    fn refresh_titles(&self, api: &HydraApi, max_age: Duration) -> Result<(), String> {
        let path = self.folder.join("titles");
        let age = path
            .metadata()
            .and_then(|file| file.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok());
        let tag = self.read().titles.tag.clone();
        let usable = age.is_some() && !tag.is_empty();
        if usable && age.is_some_and(|age| age < max_age) {
            return Ok(());
        }
        let answer = api.get_bytes_conditional("/catalogue/titles", usable.then_some(&*tag));
        let (bytes, etag) = match answer {
            Ok(Some(fresh)) => fresh,
            Ok(None) => {
                let touched = std::fs::File::options()
                    .append(true)
                    .open(&path)
                    .and_then(|file| file.set_modified(SystemTime::now()));
                return touched.map_err(|error| error.to_string());
            }
            Err(error) if usable => {
                log::warn!("[download-sources] keeping the known titles: {error}");
                return Ok(());
            }
            Err(error) => return Err(error.to_string()),
        };
        let part = self.folder.join("titles.part");
        let save = || -> std::io::Result<Titles> {
            std::fs::write(&part, &bytes)?;
            let catalogue = Catalogue::read(&part)?;
            let titles = Titles {
                tag: etag.unwrap_or_else(now_iso),
                epic_pages: catalogue
                    .epic_pages()
                    .into_iter()
                    .map(|(id, page)| (id, (page.shop, page.object_id)))
                    .collect(),
            };
            std::fs::rename(&part, &path)?;
            std::fs::write(
                self.folder.join("titles.json"),
                serde_json::to_vec(&titles)?,
            )?;
            Ok(titles)
        };
        let titles = save().map_err(|error| format!("catalogue titles: {error}"))?;
        self.write().titles = titles;
        Ok(())
    }

    fn catalogue(&self) -> Result<Catalogue, String> {
        Catalogue::read(&self.folder.join("titles"))
            .map_err(|error| format!("catalogue titles: {error}"))
    }

    /// Downloads a source again if it changed.
    fn fetch(&self, source: &Value) -> Result<Value, FetchError> {
        let id = id_of(source);
        let path = self.feed_path(&id);
        let etag = Some(text(source, "etag")).filter(|etag| !etag.is_empty() && path.exists());
        // of its own: two refreshes can fetch a source at once
        let part = self.path(&new_id(), "part");
        let fetched = fetch::fetch(text(source, "url"), etag, &part);
        let saved = match fetched {
            Ok(Fetched::NotModified) => return Ok(json!({})),
            Ok(Fetched::Saved { hash, etag }) => std::fs::rename(&part, &path)
                .map(|()| json!({ "feed": hash, "etag": etag }))
                .map_err(|error| FetchError::Unreachable(error.to_string())),
            Err(error) => Err(error),
        };
        if saved.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        saved
    }

    /// Downloads the sources that changed (`only` one, or all) and matches the
    /// ones whose downloads or titles are new. An error is the first source
    /// that failed; the others are still refreshed.
    fn refresh(
        &self,
        db: &Db,
        api: &HydraApi,
        only: Option<&str>,
        titles_max_age: Duration,
    ) -> Result<(), Problem> {
        let mut sources = stored(db);
        sources.retain(|source| match only {
            Some(id) => id_of(source) == id,
            None => is_enabled(source),
        });
        if sources.is_empty() {
            return Ok(());
        }
        // not under the lock: a slow host must not hold up a source being added
        let fetched = self.fetch_all(sources);
        let _matching = self.lock();
        let titles = if ONLINE_SERVICES {
            self.refresh_titles(api, titles_max_age).map_err(|error| {
                log::warn!("[download-sources] {error}");
                Problem::Unreachable
            })?;
            self.read().titles.tag.clone()
        } else {
            "local".to_string()
        };

        let mut first_error = None;
        let mut fail = |id: &str, problem: Problem, error: String| {
            log::warn!("[download-sources] {id}: {error}");
            update(
                db,
                id,
                &json!({ "status": "FAILED", "problem": problem.key() }),
            );
            first_error.get_or_insert(problem);
        };
        let mut outdated = Vec::new();
        for (mut source, fetched) in fetched {
            let id = id_of(&source);
            match fetched {
                Ok(fields) => {
                    update(db, &id, &fields);
                    if let (Some(source), Value::Object(fields)) = (source.as_object_mut(), fields)
                    {
                        source.extend(fields);
                    }
                }
                Err(FetchError::Unreachable(error)) if self.index(&id).is_some() => {
                    log::warn!("[download-sources] keeping the known downloads of {id}: {error}");
                }
                Err(error) => {
                    fail(&id, Problem::from(&error), error.to_string());
                    continue;
                }
            }
            let inputs = Inputs {
                version: INDEX_VERSION,
                titles: titles.clone(),
                feed: text(&source, "feed").to_string(),
            };
            let made_from: Option<Inputs> = source
                .get("inputs")
                .and_then(|inputs| serde_json::from_value(inputs.clone()).ok());
            if self.index(&id).is_none() || made_from.as_ref() != Some(&inputs) {
                set_status(db, &id, "MATCHING");
                outdated.push((id, inputs));
            } else if text(&source, "status") != "MATCHED" {
                set_status(db, &id, "MATCHED");
            }
        }

        if !outdated.is_empty() {
            let catalogue = if ONLINE_SERVICES {
                self.catalogue().map_err(|error| {
                    log::warn!("[download-sources] {error}");
                    Problem::Storage
                })?
            } else {
                Catalogue {
                    steam: Vec::new(),
                    epic: Vec::new(),
                }
            };
            let matcher = Matcher::new(&catalogue);
            for (id, inputs) in outdated {
                let started = std::time::Instant::now();
                match self.match_source(&id, &matcher) {
                    Ok(mut fields) => {
                        fields["status"] = json!("MATCHED");
                        fields["inputs"] = json!(inputs);
                        fields["updatedAt"] = json!(now_iso());
                        update(db, &id, &fields);
                        log::info!("[download-sources] matched {id} in {:?}", started.elapsed());
                    }
                    Err((problem, error)) => fail(&id, problem, error),
                }
                // removed while it was matched
                if db.get_in::<Value>(keys::DOWNLOAD_SOURCES, &id).is_none() {
                    self.delete_files(&id);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn fetch_all(&self, sources: Vec<Value>) -> Vec<(Value, Result<Value, FetchError>)> {
        let mut fetched = Vec::with_capacity(sources.len());
        for group in sources.chunks(PARALLEL_FETCHES) {
            let results = std::thread::scope(|scope| {
                let running: Vec<_> = group
                    .iter()
                    .map(|source| scope.spawn(|| self.fetch(source)))
                    .collect();
                running
                    .into_iter()
                    .map(|thread| {
                        thread.join().unwrap_or_else(|_| {
                            Err(FetchError::Unreachable("the download stopped".into()))
                        })
                    })
                    .collect::<Vec<_>>()
            });
            fetched.extend(group.iter().cloned().zip(results));
        }
        fetched
    }

    /// Matches a downloaded source and replaces its index.
    fn match_source(&self, id: &str, matcher: &Matcher) -> Result<Value, (Problem, String)> {
        let storage = |error: std::io::Error| (Problem::Storage, error.to_string());
        let text = fetch::read_text(&self.feed_path(id)).map_err(storage)?;
        let feed = Feed::parse(&text).map_err(|error| (Problem::NotASource, error))?;
        drop(text);
        if feed.downloads.is_empty() && !ONLINE_SERVICES {
            return Err((Problem::Empty, "the source has no downloads".into()));
        }
        let games = if ONLINE_SERVICES {
            self.games_by_page(&feed, matcher)
        } else {
            let mut titles: BTreeMap<String, Vec<&Download>> = BTreeMap::new();
            for download in &feed.downloads {
                if let Some(key) = local::key(download) {
                    titles.entry(key).or_default().push(download);
                }
            }
            titles
        };
        let part = self.path(id, "index.part");
        let previous = self.index(id);
        IndexFile::write(&part, &games, previous.as_deref(), &now_iso()).map_err(storage)?;
        // no reader may use the old index with the new file
        let mut loaded = self.write();
        let path = self.index_path(id);
        std::fs::rename(&part, &path).map_err(storage)?;
        let index = IndexFile::open(&path).map_err(storage)?;
        loaded.indexes.insert(id.to_string(), Arc::new(index));
        Ok(json!({ "name": feed.name, "downloadCount": feed.downloads.len() }))
    }

    /// The downloads by the catalogue page they are for.
    fn games_by_page<'a>(
        &self,
        feed: &'a Feed,
        matcher: &Matcher,
    ) -> BTreeMap<String, Vec<&'a Download>> {
        let games_of: Vec<Vec<GameId>> = matching_pool().install(|| {
            feed.downloads
                .par_iter()
                .map(|download| matcher.games_of(download))
                .collect()
        });
        let mut games: BTreeMap<String, Vec<&Download>> = BTreeMap::new();
        for (download, matched) in feed.downloads.iter().zip(&games_of) {
            for game in matched {
                // a source can name an Epic id that another page shows
                let page = self.game_key(&game.shop, &game.object_id);
                games.entry(page).or_default().push(download);
            }
        }
        games
    }

    fn delete_files(&self, id: &str) {
        self.write().indexes.remove(id);
        for path in [self.feed_path(id), self.index_path(id)] {
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::error!("[download-sources] delete {}: {error}", path.display());
            }
        }
    }
}

fn matching_pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        rayon::ThreadPoolBuilder::new()
            .num_threads((cores / MATCHING_CORES_DIVISOR).max(1))
            .thread_name(|index| format!("download-sources-{index}"))
            .build()
            .expect("the matching threads start")
    })
}

/// Sources stored by older versions: without the fields only the API used, and
/// under an id that can name a file.
fn migrate(db: &Db) {
    for (key, mut source) in db
        .entries::<serde_json::Map<String, Value>>(keys::DOWNLOAD_SOURCES)
        .unwrap_or_default()
    {
        let valid_key = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric());
        let stale = source.remove("isRemote").is_some() | source.remove("fingerprint").is_some();
        let id = if valid_key { key.clone() } else { new_id() };
        if !stale && source.get("id").and_then(Value::as_str) == Some(&id) {
            continue;
        }
        source.insert("id".into(), json!(id));
        source.insert("status".into(), json!("PENDING_MATCHING"));
        let mut batch = hydra_db::Batch::default();
        if id != key {
            batch.delete_in(keys::DOWNLOAD_SOURCES, &key);
        }
        let stored = batch
            .put_in(keys::DOWNLOAD_SOURCES, &id, &source)
            .and_then(|()| db.write(batch));
        if let Err(error) = stored {
            log::error!("[download-sources] migrate {key}: {error}");
        }
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Downloads and matches the sources again where something changed.
/// Blocking.
pub fn refresh(db: &Db, api: &HydraApi) -> Result<(), Problem> {
    migrate(db);
    Store::of(db).refresh(db, api, None, TITLES_MAX_AGE)
}

/// [`refresh`] at the user's request: also asks for new catalogue titles.
/// Blocking.
pub fn sync(db: &Db, api: &HydraApi) -> Result<(), Problem> {
    migrate(db);
    Store::of(db).refresh(db, api, None, Duration::ZERO)
}

/// Downloads one source again. Blocking.
pub fn sync_one(db: &Db, api: &HydraApi, id: &str) -> Result<(), Problem> {
    Store::of(db).refresh(db, api, Some(id), TITLES_MAX_AGE)
}

/// The source's address can't be changed on the way ([`add`] takes no
/// other; one added before may be).
pub fn is_protected(source: &Value) -> bool {
    fetch::is_protected(text(source, "url"))
}

/// Turns a source on or off; one that is off keeps its downloads, unseen.
pub fn set_enabled(db: &Db, id: &str, enabled: bool) {
    update(db, id, &json!({ "enabled": enabled }));
}

/// Names a source; an empty name brings its own back.
pub fn rename(db: &Db, id: &str, name: &str) {
    update(db, id, &json!({ "customName": name.trim() }));
}

/// Adds the source at `url` with its downloads, under `name` unless it is
/// empty. Blocking.
pub fn add(db: &Db, api: &HydraApi, url: &str, name: &str) -> Result<(), AddError> {
    let url = fetch::normalize_url(url)
        .filter(|url| fetch::is_protected(url))
        .ok_or(AddError::BadUrl)?;
    let known = |source: &Value| {
        let stored = text(source, "url");
        fetch::normalize_url(stored).as_deref().unwrap_or(stored) == url
    };
    if stored(db).iter().any(known) {
        return Err(AddError::AlreadyAdded);
    }
    let id = new_id();
    let source = json!({
        "id": id,
        "name": url,
        "customName": name.trim(),
        "enabled": true,
        "url": url,
        "status": "MATCHING",
        "downloadCount": 0,
        "createdAt": now_iso(),
    });
    db.put_in(keys::DOWNLOAD_SOURCES, &id, &source)
        .map_err(|error| {
            log::error!("[download-sources] store {id}: {error}");
            AddError::Failed(Problem::Storage)
        })?;
    Store::of(db)
        .refresh(db, api, Some(&id), TITLES_MAX_AGE)
        .map_err(|error| {
            let _ = remove(db, Some(&id));
            AddError::Failed(error)
        })
}

/// Removes a source, or all of them, with its downloads.
pub fn remove(db: &Db, id: Option<&str>) -> Result<(), hydra_db::Error> {
    let ids: Vec<String> = match id {
        Some(id) => vec![id.to_string()],
        None => db
            .entries::<Value>(keys::DOWNLOAD_SOURCES)?
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
    };
    for id in ids {
        db.delete_in(keys::DOWNLOAD_SOURCES, &id)?;
        Store::of(db).delete_files(&id);
    }
    Ok(())
}

fn listed((id, name, mut download): (String, String, Value)) -> Value {
    download["id"] = json!(format!(
        "{id}:{}:{}",
        text(&download, "uploadDate"),
        text(&download, "title")
    ));
    download["downloadSourceId"] = json!(id);
    download["downloadSourceName"] = json!(name);
    download["unavailableUris"] = json!([]);
    download
}

/// A game's downloads in every source that is on, newest first. Reads the
/// disk.
pub fn downloads(db: &Db, shop: &str, object_id: &str, title: &str) -> Vec<Value> {
    let mut downloads: Vec<Value> = Store::of(db)
        .downloads(db, shop, object_id, title)
        .into_iter()
        .map(listed)
        .collect();
    downloads.sort_by(|a, b| text(b, "uploadDate").cmp(text(a, "uploadDate")));
    downloads
}

/// Which of `games` (an id and Steam's title each) a source that is on has
/// downloads of. Remembered until the sources change. Slow the first time:
/// call it from a worker.
pub fn available(db: &Db, games: &[(String, String)]) -> HashSet<String> {
    /// The indexes the answers are from, and the answers by game.
    type Known = (Vec<Arc<IndexFile>>, HashMap<String, bool>);
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let store = Store::of(db);
    let indexes: Vec<Arc<IndexFile>> = stored(db)
        .iter()
        .filter(|source| is_enabled(source))
        .filter_map(|source| store.index(&id_of(source)))
        .collect();
    if indexes.is_empty() {
        return HashSet::new();
    }
    let key = |(id, title): &(String, String)| format!("{id}:{title}");
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let unknown: Vec<&(String, String)> = {
        let mut known = known();
        let same = known.0.len() == indexes.len()
            && known.0.iter().zip(&indexes).all(|(a, b)| Arc::ptr_eq(a, b));
        if !same {
            *known = (indexes.clone(), HashMap::new());
        }
        games
            .iter()
            .filter(|game| !known.1.contains_key(&key(game)))
            .collect()
    };
    // not under the lock
    let files: Vec<&IndexFile> = indexes.iter().map(|index| &**index).collect();
    let answers: Vec<(String, bool)> = std::thread::scope(|scope| {
        let parts: Vec<_> = unknown
            .chunks(unknown.len().div_ceil(4).max(1))
            .map(|part| {
                let files = &files;
                scope.spawn(move || {
                    part.iter()
                        .map(|game| {
                            let found = local::keys_of(files, "steam", &game.0, &game.1);
                            (key(game), found.iter().any(|keys| !keys.is_empty()))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_default())
            .collect()
    });
    let mut known = known();
    known.1.extend(answers);
    games
        .iter()
        .filter(|game| known.1.get(&key(game)) == Some(&true))
        .map(|game| game.0.clone())
        .collect()
}

/// Whether a source that is on has something to install.
pub fn any_enabled(db: &Db) -> bool {
    stored(db).iter().any(is_enabled)
}

/// The names of the sources with downloads of a game.
fn names(db: &Db, shop: &str, object_id: &str, title: &str) -> Vec<String> {
    let mut names: Vec<String> = Store::of(db)
        .downloads(db, shop, object_id, title)
        .into_iter()
        .map(|(_, name, _)| name)
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// Lists each game's sources in its `downloadSources`, for the cards: the API
/// does not know them.
pub fn set_names(db: &Db, games: &mut [Value]) {
    for game in games {
        let names = names(
            db,
            text(game, "shop"),
            text(game, "objectId"),
            text(game, "title"),
        );
        if let Some(game) = game.as_object_mut() {
            game.insert("downloadSources".into(), json!(names));
        }
    }
}

/// The games (`shop:objectId`) that the sources `ids` have downloads of, for
/// the catalogue's filter.
pub fn games_of(db: &Db, ids: &[String]) -> Vec<String> {
    let store = Store::of(db);
    let loaded = store.read();
    let games: std::collections::BTreeSet<&String> = ids
        .iter()
        .filter_map(|id| loaded.indexes.get(id))
        .flat_map(|index| index.games())
        .collect();
    games.into_iter().cloned().collect()
}

#[cfg(test)]
mod tests;
