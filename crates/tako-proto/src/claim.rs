//! Agent mode, step 4.4: file claims in a `shared_aware` worktree. An agent claims the paths it
//! is about to edit (globs relative to the repo top, like `src/export/**`), sees who holds a
//! path it wants, and releases its claims when done. Claims lapse at their expiry.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// Every method here.
pub const ALL: &[&str] = &[Claim::NAME, Claims::NAME, Release::NAME];

method!(
    /// Claims paths in the caller's shared_aware worktree; refused with the holder on a clash.
    Claim = "agent.claim", ClaimParams => Vec<ClaimRow>
);
method!(
    /// The open claims in the caller's task workspace, everyone's.
    Claims = "agent.claims", ClaimsParams => Vec<ClaimRow>
);
method!(
    /// Releases the caller's claims on `glob`, or all of them.
    Release = "agent.release", ReleaseParams => Released
);

/// Params of [`Claim`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimParams {
    /// Globs relative to the repo top: `*` and `?` within a name, `**` for any depth.
    pub globs: Vec<String>,
    /// Why, shown to anyone who clashes.
    #[serde(default)]
    pub note: Option<String>,
    /// Minutes until the claim lapses; the daemon's default when absent.
    #[serde(default)]
    pub minutes: Option<u32>,
}

/// Params of [`Claims`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimsParams {}

/// Params of [`Release`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseParams {
    /// The glob to release; all of the caller's claims when absent.
    #[serde(default)]
    pub glob: Option<String>,
}

/// One open claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimRow {
    /// The glob.
    pub glob: String,
    /// The holder's handle.
    pub holder: String,
    /// Why.
    pub note: Option<String>,
    /// When it lapses, unix ms.
    pub expires_at: Option<i64>,
}

/// What [`Release`] answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Released {
    /// How many claims were released.
    pub released: u32,
}
