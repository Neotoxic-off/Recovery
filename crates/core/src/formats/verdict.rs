use serde::{Deserialize, Serialize};

/// Result of reading a whole file, not just its structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Verdict {
    /// Every part that can be checked is consistent to the end.
    Verified,
    /// Every frame of the video is in place. Its picture is not decoded, so damage
    /// inside a frame goes unnoticed.
    Consistent,
    /// Reading stopped making sense after this share of the file, if it is known.
    Damaged { intact_percent: Option<u8> },
    /// The format has no check this app can run; its structure looks right.
    Unchecked,
}

impl Verdict {
    /// Never 100: something is wrong with the file.
    #[must_use]
    pub fn damaged(done: u64, total: u64) -> Self {
        let percent = done.saturating_mul(100).checked_div(total).unwrap_or(0).min(99);
        Self::Damaged { intact_percent: u8::try_from(percent).ok() }
    }
}
