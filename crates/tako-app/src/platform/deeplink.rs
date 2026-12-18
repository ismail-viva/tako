//! Deep links: `tako://task/SHOP-42` opens a task, `tako://needs` the Needs you screen,
//! `tako://new` the New task overlay and `tako://open` just brings the window forward. The
//! Linux launcher's quick actions and a second launch hand their link to the running app as
//! one of these.

use tako_core::handle::TaskKey;

/// The scheme Tako registers.
pub(crate) const SCHEME: &str = "tako";

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeepLink {
    /// A task's detail, by key.
    Task(String),
    /// The Needs you screen.
    NeedsYou,
    /// The New task overlay.
    NewTask,
    /// Only bring the window forward.
    Open,
}

impl DeepLink {
    /// The link as a URL, the inverse of [`parse`].
    #[must_use]
    pub(crate) fn url(&self) -> String {
        match self {
            Self::Task(key) => format!("{SCHEME}://task/{key}"),
            Self::NeedsYou => format!("{SCHEME}://needs"),
            Self::NewTask => format!("{SCHEME}://new"),
            Self::Open => format!("{SCHEME}://open"),
        }
    }
}

/// Parses a `tako://` URL. The scheme and host are case-blind, a trailing slash, query or
/// fragment is ignored, and a task key must be a canonical `PREFIX-NUMBER` (lower case is
/// raised). Anything else is `None`.
#[must_use]
pub(crate) fn parse(url: &str) -> Option<DeepLink> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next()?.to_ascii_lowercase();
    let arg = parts.next();
    if parts.next().is_some() {
        return None;
    }
    match (host.as_str(), arg) {
        ("task", Some(key)) => {
            let key: TaskKey = key.to_ascii_uppercase().parse().ok()?;
            Some(DeepLink::Task(key.to_string()))
        }
        ("needs" | "needs-you", None) => Some(DeepLink::NeedsYou),
        ("new" | "new-task", None) => Some(DeepLink::NewTask),
        ("open", None) => Some(DeepLink::Open),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{DeepLink, parse};

    #[test]
    fn a_task_link_opens_the_task() {
        let shop = Some(DeepLink::Task("SHOP-42".into()));
        assert_eq!(parse("tako://task/SHOP-42"), shop);
        assert_eq!(parse("tako://task/SHOP-42/"), shop);
        assert_eq!(parse("TAKO://Task/shop-42"), shop);
        assert_eq!(parse("tako://task/SHOP-42?from=mail#top"), shop);
        assert_eq!(parse("  tako://task/SHOP-42\n"), shop);
    }

    #[test]
    fn screens_have_their_own_links() {
        assert_eq!(parse("tako://needs"), Some(DeepLink::NeedsYou));
        assert_eq!(parse("tako://needs-you/"), Some(DeepLink::NeedsYou));
        assert_eq!(parse("tako://new"), Some(DeepLink::NewTask));
        assert_eq!(parse("tako://open"), Some(DeepLink::Open));
    }

    #[test]
    fn bad_links_are_refused() {
        for bad in [
            "",
            "tako:",
            "tako://",
            "http://task/SHOP-42",
            "takox://task/SHOP-42",
            "tako://task",
            "tako://task/",
            "tako://task/SHOP",
            "tako://task/SHOP-0",
            "tako://task/SHOP-042",
            "tako://task/SHOP-4x",
            "tako://task/SHOP-42/extra",
            "tako://task/../../etc",
            "tako://needs/1",
            "tako://settings",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn url_round_trips() {
        for link in [
            DeepLink::Task("SHOP-42".into()),
            DeepLink::NeedsYou,
            DeepLink::NewTask,
            DeepLink::Open,
        ] {
            assert_eq!(parse(&link.url()), Some(link));
        }
    }
}
