//! Which cloud save UI a game gets: the hero's cloud button, what opening it
//! leads to, and the cloud categories of the game options modal.

/// Whether a game has the cloud save UI (the hero's widget and the Hydra Cloud
/// category).
pub fn has_cloud_saves(shop: &str) -> bool {
    matches!(shop, "steam" | "epic")
}

/// What opening the cloud saves leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessAction {
    SignIn,
    Paywall,
    Open,
}

/// Sign in when signed out, the paywall without a subscription, else open.
pub fn access_action(authenticated: bool, has_active_subscription: bool) -> AccessAction {
    if !authenticated {
        AccessAction::SignIn
    } else if !has_active_subscription {
        AccessAction::Paywall
    } else {
        AccessAction::Open
    }
}

/// What the options modal's categories depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CategoryAvailability {
    pub access: AccessAction,
    pub show_v2: bool,
    pub show_epic_cloud: bool,
    pub show_downloads: bool,
}

/// The cloud categories between Customization and Compatibility, in order.
/// Epic sits after Hydra Cloud.
pub fn cloud_categories(availability: CategoryAvailability) -> Vec<&'static str> {
    let mut categories = Vec::new();
    let show_hydra = availability.access != AccessAction::SignIn;
    if show_hydra && availability.show_v2 {
        categories.push("hydra_cloud");
    }
    if availability.show_epic_cloud {
        categories.push("epic_cloud");
    }
    categories
}

/// A category that went away falls back to General.
pub fn available_category<'a>(category: &'a str, availability: CategoryAvailability) -> &'a str {
    let open = availability.access == AccessAction::Open;
    let unavailable = match category {
        "hydra_cloud" => !availability.show_v2 || !open,
        "downloads" => !availability.show_downloads,
        "epic_cloud" => !availability.show_epic_cloud,
        _ => false,
    };
    if unavailable { "general" } else { category }
}

/// Whether the modal picks its category again: (visible, initial category)
/// before and now.
pub fn should_initialize_category(
    previous: (bool, Option<&str>),
    current: (bool, Option<&str>),
) -> bool {
    current.0 && (!previous.0 || previous.1 != current.1)
}
