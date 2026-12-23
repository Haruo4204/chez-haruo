//! Which games use cloud saves v2.

use serde_json::Value;

/// Steam and Epic games.
pub fn is_v2_eligible(shop: &str) -> bool {
    shop == "steam" || shop == "epic"
}

pub fn access_action(is_authenticated: bool, has_subscription: bool) -> &'static str {
    if !is_authenticated {
        "sign-in"
    } else if !has_subscription {
        "paywall"
    } else {
        "open"
    }
}

/// The hero's cloud save mode: "v2" or None (Hydra has no legacy cloud saves).
pub fn hero_mode(shop: &str) -> Option<&'static str> {
    is_v2_eligible(shop).then_some("v2")
}

/// Whether a game has an executable to sync for.
pub fn has_executable_selection(executable_path: Option<&str>) -> bool {
    executable_path.is_some_and(|p| !p.is_empty())
}

/// [`has_executable_selection`] of a game record.
pub fn has_executable_selection_for(game: &Value) -> bool {
    has_executable_selection(game.get("executablePath").and_then(Value::as_str))
}
