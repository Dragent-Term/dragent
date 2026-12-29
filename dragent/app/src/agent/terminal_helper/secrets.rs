//! Passwords, keys and tokens, taken out of what the terminal shows before
//! an agent gets it.

use std::path::Path;

pub(super) use dragent_host::masking::is_random;
pub(crate) use dragent_host::masking::{mask, names_a_secret, Known};
use dragent_host::masking::tidy;

/// The secrets of the project `folder` is in: what its `.env` files and the
/// environment say, and what was typed in commands. Reads the disk.
pub(crate) fn known_in(folder: &Path) -> Vec<Known> {
    let mut known = dragent_host::masking::known_in(folder);
    known.extend(super::typed::remembered());
    tidy(known)
}
