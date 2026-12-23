//! Help: the guide articles.
//!
//! A guide link carries an article key, mapped to a WorkWonders translation id. Those ids are the help
//! center's public article pages
//! (`help.hydralauncher.gg/knowledge/article/<id>`), which Hydra opens in the
//! browser.
//!
//! The support chat (Chatwoot) and the WorkWonders changelog and feedback
//! widgets are not part of Hydra.

const ARTICLE_URL: &str = "https://help.hydralauncher.gg/knowledge/article";

/// The article's translation id.
fn article_id(key: &str) -> Option<u32> {
    Some(match key {
        "cannot-write-directory" => 4122,
        "seeding" => 4116,
        "peers-and-seeds" => 4119,
        "steam-achievements" => 4140,
        "downloading-metadata" => 7773,
        _ => return None,
    })
}

/// The help center page for `key`.
pub fn article_url(key: &str) -> Option<String> {
    article_id(key).map(|id| format!("{ARTICLE_URL}/{id}"))
}

/// A guide link's click: the article in the browser. Unknown keys do
/// nothing.
pub fn open_article(key: &str) {
    // the articles are on Hydra's site
    if !hydra_core::config::ONLINE_SERVICES {
        return;
    }
    match article_url(key) {
        Some(url) => crate::services::checkout::open_external(&url),
        None => log::warn!("No help article for {key}"),
    }
}
