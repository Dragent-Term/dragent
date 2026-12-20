//! Direct GitHub API access for the Rust host.
//!
//! `gh` stays the source of credentials (or `GH_TOKEN`/`GITHUB_TOKEN`), but the
//! request itself is made here over HTTP instead of spawning the CLI for every
//! operation. `gh` remains the fallback when no token or repository is found.

mod client;
mod token;

pub use client::{
    api, create_pull_request_from_head, current_pull_request, graphql, repository_slug,
    repository_url, try_execute, user_login, verify_token,
};
pub use token::stored as stored_token;
