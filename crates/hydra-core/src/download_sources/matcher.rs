//! Finds the catalogue games that a download is for by title.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::catalogue::{Catalogue, EpicListing, GameId};
use super::feed::Download;
use super::segments::{
    SegmentOptions, has_official_tag, is_cheat_release, is_demo, is_pack, title_segments,
    without_marker,
};
use super::titles::{
    EXACT_SCORE, RAW_TITLE_PREFIX, VariantOptions, after_official_suffix,
    ends_with_official_suffix, first_token, has_non_latin_letter, is_build_version,
    is_source_metadata, match_score, pc_download_variants, suffix_after, title_variants,
    token_count, trim, without_download_word, without_trailing_metadata,
};

/// A shorter title that several games share matches only its exact name.
const SHARED_TITLE_MIN_TOKENS: usize = 3;
const ALIAS_PENALTY: i32 = 1;

struct Entry {
    page: u32,
    title: Box<str>,
    tokens: usize,
    /// "Subtitle: Title" of a game called "Title: Subtitle".
    reordered: bool,
    punctuated: bool,
    epic: bool,
    demo: bool,
}

#[derive(Default)]
struct TitleIndex {
    by_first_token: HashMap<Box<str>, Vec<Entry>>,
}

impl TitleIndex {
    fn get(&self, key: &str) -> &[Entry] {
        self.by_first_token.get(key).map_or(&[], Vec::as_slice)
    }

    fn insert(&mut self, entry: Entry) {
        let key = if entry.title.starts_with(RAW_TITLE_PREFIX) {
            &*entry.title
        } else {
            first_token(&entry.title)
        };
        match self.by_first_token.get_mut(key) {
            Some(entries) => entries.push(entry),
            None => {
                self.by_first_token.insert(key.into(), vec![entry]);
            }
        }
    }

    fn contains(&self, title: &str) -> bool {
        let key = if title.starts_with(RAW_TITLE_PREFIX) {
            title
        } else {
            first_token(title)
        };
        self.get(key).iter().any(|entry| &*entry.title == title)
    }

    /// Longer titles first.
    fn sort(&mut self) {
        for entries in self.by_first_token.values_mut() {
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.tokens));
            entries.shrink_to_fit();
        }
    }

    fn shared_titles(&self) -> HashSet<Box<str>> {
        let mut shared = HashSet::new();
        for entries in self.by_first_token.values() {
            let mut pages: HashMap<&str, u32> = HashMap::new();
            for entry in entries {
                if *pages.entry(&entry.title).or_insert(entry.page) != entry.page {
                    shared.insert(entry.title.clone());
                }
            }
        }
        shared
    }
}

fn raw_title(title: &str) -> String {
    format!("{RAW_TITLE_PREFIX}{}", trim(title).to_lowercase())
}

/// A PC game page's titles, with how each was derived.
#[derive(Default)]
struct PageTitles(Vec<(String, bool, bool)>);

impl PageTitles {
    fn set(&mut self, title: String, reordered: bool, punctuated: bool) {
        match self.0.iter_mut().find(|(known, ..)| *known == title) {
            Some(known) if !reordered => *known = (title, reordered, punctuated),
            Some(_) => {}
            None => self.0.push((title, reordered, punctuated)),
        }
    }

    fn add_variants(&mut self, original: &str, title: &str, epic: bool, reordered: bool) {
        let options = VariantOptions {
            keep_parentheses: !epic && has_official_tag(title),
            mixed_script_alias: true,
        };
        for variant in title_variants(title, options) {
            self.set(variant, reordered, original.contains(['/', '×']));
        }
    }

    fn of(title: &str, epic: bool) -> Self {
        let mut titles = Self::default();
        titles.add_variants(title, title, epic, false);
        if !title.is_ascii() {
            titles.set(raw_title(title), false, false);
        }
        if !epic
            && let Some((name, subtitle)) = title.split_once(':')
            && !name.is_empty()
        {
            let (name, subtitle) = (trim(name), trim(subtitle));
            if !name.is_empty() && !subtitle.is_empty() {
                titles.add_variants(title, &format!("{subtitle}: {name}"), epic, true);
            }
        }
        titles
    }
}

struct PcIndex {
    titles: TitleIndex,
    shared: HashSet<Box<str>>,
    pages: Vec<GameId>,
    /// Pages of one game in several stores have the same group.
    groups: HashMap<u32, u32>,
    steam_page_of_group: HashMap<u32, Option<u32>>,
}

impl PcIndex {
    fn new(catalogue: &Catalogue) -> Self {
        let mut index = Self {
            titles: TitleIndex::default(),
            shared: HashSet::new(),
            pages: Vec::new(),
            groups: HashMap::new(),
            steam_page_of_group: HashMap::new(),
        };
        let mut page_ids: HashMap<GameId, u32> = HashMap::new();
        let mut aliases = Vec::new();
        for game in &catalogue.steam {
            let page = index.page(&mut page_ids, GameId::steam(&game.id));
            if game.group != 0 {
                index.groups.insert(page, game.group);
                index
                    .steam_page_of_group
                    .entry(game.group)
                    .and_modify(|only| *only = None)
                    .or_insert(Some(page));
            }
            let demo = is_demo(&game.title);
            index.insert(page, PageTitles::of(&game.title, false), false, demo);
            if let Some(alias) = &game.english_title
                && has_non_latin_letter(&game.title)
                && is_demo(alias) == demo
            {
                aliases.push((page, PageTitles::of(alias, false), demo));
            }
        }
        for listing in &catalogue.epic {
            let EpicListing { title, page, .. } = listing;
            let page = index.page(&mut page_ids, page.clone());
            if listing.group != 0 {
                index.groups.insert(page, listing.group);
            }
            let demo = listing.kind.eq_ignore_ascii_case("demo") || is_demo(title);
            index.insert(page, PageTitles::of(title, true), true, demo);
        }
        for (_, titles, _) in &mut aliases {
            titles.0.retain(|(title, ..)| !index.titles.contains(title));
        }
        for (page, titles, demo) in aliases {
            index.insert(page, titles, false, demo);
        }
        index.titles.sort();
        index.shared = index.titles.shared_titles();
        index
    }

    fn page(&mut self, ids: &mut HashMap<GameId, u32>, page: GameId) -> u32 {
        if let Some(id) = ids.get(&page) {
            return *id;
        }
        let id = self.pages.len() as u32;
        self.pages.push(page.clone());
        ids.insert(page, id);
        id
    }

    fn insert(&mut self, page: u32, titles: PageTitles, epic: bool, demo: bool) {
        for (title, reordered, punctuated) in titles.0 {
            self.titles.insert(Entry {
                page,
                tokens: token_count(&title),
                title: title.into(),
                reordered,
                punctuated,
                epic,
                demo,
            });
        }
    }

    fn is_steam(&self, page: u32) -> bool {
        self.pages[page as usize].shop == "steam"
    }

    fn steam_page(&self, page: u32) -> Option<u32> {
        if self.is_steam(page) {
            return Some(page);
        }
        *self.steam_page_of_group.get(self.groups.get(&page)?)?
    }
}

#[derive(Clone)]
struct Candidate {
    page: u32,
    tokens: usize,
    edition: bool,
    punctuated: bool,
    direct: bool,
    score: i32,
}

impl Candidate {
    fn replaces(&self, other: &Self) -> bool {
        (self.edition && !other.edition)
            || (self.punctuated && !other.punctuated)
            || (self.edition == other.edition
                && self.punctuated == other.punctuated
                && self.tokens < other.tokens)
    }
}

/// Whether a download named `variant` can be the plain game `title` and not
/// another game that starts with the same words.
fn is_plain_release(variant: &str, title: &str) -> bool {
    if without_trailing_metadata(variant) == title {
        return true;
    }
    let suffix = suffix_after(variant, title).unwrap_or_default();
    let rest = after_official_suffix(suffix).unwrap_or(suffix);
    rest.is_empty() || is_build_version(rest)
}

/// One search over the PC index.
struct PcSearch<'a> {
    index: &'a PcIndex,
    /// Epic pages count as the Steam page of the same game.
    steam_only: bool,
    demo: bool,
    found: Vec<Candidate>,
}

impl PcSearch<'_> {
    fn visit(&mut self, key: &str, variant: &str, also_exact: &str, alias: bool) {
        let index = self.index;
        for entry in index.titles.get(key) {
            if entry.demo != self.demo {
                continue;
            }
            let page = if self.steam_only {
                match index.steam_page(entry.page) {
                    Some(page) => page,
                    None => continue,
                }
            } else {
                entry.page
            };
            let mut exact = variant == &*entry.title || also_exact == &*entry.title;
            let suffix = suffix_after(variant, &entry.title);
            if entry.reordered && suffix.is_some_and(is_source_metadata) {
                exact = true;
            }
            if !exact && (entry.reordered || suffix.is_none()) {
                continue;
            }
            if !exact
                && entry.tokens < SHARED_TITLE_MIN_TOKENS
                && index.shared.contains(&entry.title)
                && !is_plain_release(variant, &entry.title)
            {
                continue;
            }
            let mut score = if exact {
                EXACT_SCORE
            } else {
                match_score(variant, &entry.title)
            };
            if alias {
                score -= ALIAS_PENALTY;
            }
            if entry.epic && score <= 0 {
                continue;
            }
            self.add(Candidate {
                page,
                tokens: entry.tokens,
                edition: ends_with_official_suffix(&entry.title),
                punctuated: entry.punctuated,
                direct: exact && !alias,
                score: score.max(0),
            });
        }
    }

    fn add(&mut self, mut next: Candidate) {
        let Some(known) = self.found.iter_mut().find(|c| c.page == next.page) else {
            self.found.push(next);
            return;
        };
        next.direct |= known.direct;
        next.score = next.score.max(known.score);
        if next.replaces(known) {
            *known = next;
        } else {
            known.direct = next.direct;
            known.score = next.score;
        }
    }

    fn search(
        index: &PcIndex,
        segments: &[String],
        steam_only: bool,
        keep_parentheses: bool,
    ) -> Vec<Candidate> {
        let mut search = PcSearch {
            index,
            steam_only,
            demo: false,
            found: Vec::new(),
        };
        for segment in segments {
            search.demo = is_demo(segment);
            if !segment.is_ascii() {
                let raw = raw_title(segment);
                search.visit(&raw, &raw, &raw, false);
            }
            let original = title_variants(
                segment,
                VariantOptions {
                    keep_parentheses,
                    mixed_script_alias: true,
                },
            );
            for variant in pc_download_variants(segment, keep_parentheses) {
                let alias = !original.contains(&variant);
                search.visit(
                    first_token(&variant),
                    &variant,
                    without_download_word(&variant),
                    alias,
                );
                // "Dark Siders" is also "Darksiders".
                if let Some((first, rest)) = variant.split_once(' ') {
                    let joined = format!("{first}{rest}");
                    search.visit(first_token(&joined), &joined, &joined, alias);
                }
            }
        }
        let mut found = best_editions(search.found);
        found.sort_by_key(|candidate| candidate.tokens);
        found
    }
}

/// Exact names, else the most specific edition.
fn best_editions(found: Vec<Candidate>) -> Vec<Candidate> {
    let keep = |test: fn(&Candidate) -> bool| -> Vec<Candidate> {
        found.iter().filter(|c| test(c)).cloned().collect()
    };
    let direct = keep(|c| c.direct);
    if !direct.is_empty() {
        return direct;
    }
    let mut qualified = keep(|c| c.edition);
    if qualified.is_empty() {
        qualified = keep(|c| c.punctuated);
    }
    let Some(most) = qualified.iter().map(|c| c.tokens).max() else {
        return found;
    };
    qualified.retain(|c| c.tokens == most);
    qualified
}

fn pc_candidates(title: &str, index: &PcIndex, steam_only: bool) -> Vec<Candidate> {
    if !is_pack(title) {
        let whole = PcSearch::search(
            index,
            &[without_marker(title)],
            steam_only,
            has_official_tag(title),
        );
        if whole.iter().any(|candidate| candidate.direct) {
            return whole;
        }
    }
    let options = SegmentOptions {
        keep_demo_tags: true,
        ..Default::default()
    };
    let named = title_segments(
        title,
        SegmentOptions {
            keep_official_tags: true,
            keep_slashes: true,
            ..options
        },
    );
    let found = PcSearch::search(index, &named, steam_only, false);
    if !found.is_empty() {
        return found;
    }
    PcSearch::search(index, &title_segments(title, options), steam_only, false)
}

/// The best candidates; `None` when they are different games and one of them
/// is an Epic page.
fn choose(mut found: Vec<Candidate>, index: &PcIndex) -> Option<Vec<Candidate>> {
    let best = found.iter().map(|c| c.score).max().unwrap_or_default();
    found.retain(|c| c.score == best);
    if best == 0 {
        let most = found.iter().map(|c| c.tokens).max().unwrap_or_default();
        found.retain(|c| c.tokens == most);
    }
    let games: HashSet<Result<u32, u32>> = found
        .iter()
        .map(|c| index.groups.get(&c.page).copied().ok_or(c.page))
        .collect();
    let ambiguous = games.len() > 1 && found.iter().any(|c| !index.is_steam(c.page));
    (!ambiguous).then_some(found)
}

fn match_pc(title: &str, index: &PcIndex) -> Vec<GameId> {
    let segments = if is_pack(title) {
        title_segments(
            title,
            SegmentOptions {
                keep_official_tags: true,
                keep_demo_tags: true,
                keep_slashes: false,
            },
        )
    } else {
        vec![title.to_string()]
    };
    let mut pages: Vec<u32> = Vec::new();
    let mut add = |found: Vec<Candidate>| {
        for candidate in found {
            if !pages.contains(&candidate.page) {
                pages.push(candidate.page);
            }
        }
    };
    for segment in &segments {
        let Some(chosen) = choose(pc_candidates(segment, index, false), index) else {
            return Vec::new();
        };
        let epic_only = !chosen.is_empty() && !chosen.iter().any(|c| index.is_steam(c.page));
        add(chosen);
        if epic_only {
            let mut steam = choose(pc_candidates(segment, index, true), index).unwrap_or_default();
            steam.retain(|candidate| candidate.score > 0);
            add(steam);
        }
    }
    pages
        .into_iter()
        .map(|page| index.pages[page as usize].clone())
        .collect()
}

/// Matches downloads against the catalogue. The index is built on first use.
pub struct Matcher<'a> {
    catalogue: &'a Catalogue,
    pc: OnceLock<PcIndex>,
}

impl<'a> Matcher<'a> {
    pub fn new(catalogue: &'a Catalogue) -> Self {
        Self {
            catalogue,
            pc: OnceLock::new(),
        }
    }

    /// Downloads for another platform than PC match nothing.
    pub fn games_of(&self, download: &Download) -> Vec<GameId> {
        if let Some(game) = &download.game {
            return vec![game.clone()];
        }
        if download.platform.is_some() {
            return Vec::new();
        }
        self.games_of_title(&download.title)
    }

    pub fn games_of_title(&self, title: &str) -> Vec<GameId> {
        if is_cheat_release(title) {
            return Vec::new();
        }
        let index = self.pc.get_or_init(|| PcIndex::new(self.catalogue));
        match_pc(title, index)
    }
}
