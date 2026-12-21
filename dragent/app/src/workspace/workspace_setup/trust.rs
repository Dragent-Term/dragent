//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::{
    auto_init::*, card::*, detected::*, lifecycle::*, project_actions::*, recipes::*, setup_run::*,
};
use dragent_workspace_setup::config::{cleanup_hash, config_hash, setup_hash, WorkspaceConfig};
use dragent_workspace_setup::paths::main_checkout_of;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where setup state lives for this organisation (init records,
/// launches, and the config-trust file below).
pub(crate) fn state_dir() -> PathBuf {
    dragent_paths::organisation_dir().join("workspace-setup")
}

pub(super) fn trusted_file() -> PathBuf {
    state_dir().join("trusted-configs.json")
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

// ── Content trust ────────────────────────────────────────────────────

/// One approved config content for a project, trusted in two halves:
/// setup-executed content (`hash`) and cleanup steps
/// (`cleanup_hash`), each with earlier approvals so switching
/// branches (whose committed config differs) does not re-ask for
/// content already approved once. Editing only one half never
/// re-asks for the other. `legacy` holds whole-config hashes approved
/// before the split; each counts as approval for both halves, so
/// pre-split approvals keep working for the exact content they
/// approved (and only that content).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct TrustedEntry {
    /// Setup-content hash approval.
    pub(super) hash: String,
    #[serde(default)]
    pub(super) previous: Vec<String>,
    /// Cleanup-steps hash approval.
    #[serde(default)]
    pub(super) cleanup_hash: String,
    #[serde(default)]
    pub(super) cleanup_previous: Vec<String>,
    /// Whole-config hashes approved before the split.
    #[serde(default)]
    pub(super) legacy: Vec<String>,
    /// Whether the split fields have been seeded. Pre-split files
    /// load with this false and are migrated on load.
    #[serde(default)]
    pub(super) split: bool,
    pub(super) approved_at_ms: i64,
}

impl TrustedEntry {
    pub(super) fn setup_ok(&self, setup: &str, whole: &str) -> bool {
        self.hash == setup
            || self.previous.iter().any(|old| old == setup)
            || self.legacy.iter().any(|old| old == whole)
    }

    pub(super) fn cleanup_ok(&self, cleanup: &str, whole: &str) -> bool {
        self.cleanup_hash == cleanup
            || self.cleanup_previous.iter().any(|old| old == cleanup)
            || self.legacy.iter().any(|old| old == whole)
    }

    /// Whether this entry records any approval in either half. A
    /// project with an approval (reviewed or seeded) gates on exact
    /// hashes only; seeding from whole-project trust happens solely
    /// for entries with none.
    pub(super) fn has_approval(&self) -> bool {
        !self.hash.is_empty()
            || !self.cleanup_hash.is_empty()
            || !self.previous.is_empty()
            || !self.cleanup_previous.is_empty()
            || !self.legacy.is_empty()
    }

    /// Seed the split fields from a pre-split whole-config approval:
    /// the old entry approves both halves for its exact content.
    /// Returns true when anything changed.
    pub(super) fn migrate_legacy(&mut self) -> bool {
        if self.split || self.hash.is_empty() {
            return false;
        }
        let mut legacy = vec![self.hash.clone()];
        for old in &self.previous {
            if !legacy.contains(old) {
                legacy.push(old.clone());
            }
        }
        self.cleanup_hash = self.hash.clone();
        self.cleanup_previous = self.previous.clone();
        self.legacy = legacy;
        self.split = true;
        true
    }
}

/// Approved `.dragent/workspace.json` contents, keyed by main checkout,
/// plus the content hashes whose card the person dismissed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct TrustedConfigs {
    #[serde(default)]
    pub(super) repos: BTreeMap<String, TrustedEntry>,
    /// Multi-repo anchor folders: approved anchor-setup contents,
    /// keyed by [`folder_trust_key`] (anchor path + execution host).
    /// Separate from `repos` because a plain anchor has no main
    /// checkout to key on, and its setup must never run on a task
    /// folder's say-so alone.
    #[serde(default)]
    pub(super) folders: BTreeMap<String, TrustedEntry>,
    #[serde(default, deserialize_with = "dismissed_hashes")]
    pub(super) dismissed: BTreeMap<String, Vec<String>>,
}

/// Old saves kept one hash per repository; keep every hash now.
fn dismissed_hashes<'de, D>(deserializer: D) -> Result<BTreeMap<String, Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize as _;
    let raw = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .filter_map(|(key, value)| {
            let hashes = match value {
                serde_json::Value::String(hash) => vec![hash],
                serde_json::Value::Array(items) => items
                    .into_iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect(),
                _ => return None,
            };
            Some((key, hashes))
        })
        .collect())
}

impl TrustedConfigs {
    pub(super) fn load() -> Self {
        let mut store: Self = std::fs::read_to_string(trusted_file())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if store.migrate_legacy() {
            store.save();
        }
        store
    }

    /// Seed split approvals from pre-split whole-config approvals
    /// (both halves, exact content only). Returns true when changed.
    pub(super) fn migrate_legacy(&mut self) -> bool {
        let mut changed = false;
        for entry in self.repos.values_mut() {
            changed |= entry.migrate_legacy();
        }
        for entry in self.folders.values_mut() {
            changed |= entry.migrate_legacy();
        }
        changed
    }

    /// Persist the store. Returns whether the write landed, so a
    /// seeded approval that cannot be recorded can fail closed
    /// instead of trusting content for one run only.
    pub(super) fn save(&self) -> bool {
        let path = trusted_file();
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                return false;
            }
        }
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return false;
        };
        let part = path.with_extension("json.part");
        std::fs::write(&part, text).is_ok() && std::fs::rename(&part, &path).is_ok()
    }

    pub(super) fn is_trusted(&self, main: &str, setup: &str, whole: &str) -> bool {
        self.repos
            .get(main)
            .is_some_and(|entry| entry.setup_ok(setup, whole))
    }

    pub(super) fn trust(&mut self, main: &str, hash: &str) {
        let entry = self.repos.entry(main.to_string()).or_default();
        entry.split = true;
        if entry.hash != hash && !entry.hash.is_empty() {
            entry.previous.retain(|old| old != hash);
            entry.previous.insert(0, std::mem::take(&mut entry.hash));
        }
        entry.hash = hash.to_string();
        entry.approved_at_ms = now_ms();
        self.dismissed.remove(main);
    }

    pub(super) fn is_cleanup_trusted(&self, main: &str, cleanup: &str, whole: &str) -> bool {
        self.repos
            .get(main)
            .is_some_and(|entry| entry.cleanup_ok(cleanup, whole))
    }

    pub(super) fn trust_cleanup(&mut self, main: &str, hash: &str) {
        let entry = self.repos.entry(main.to_string()).or_default();
        entry.split = true;
        if entry.cleanup_hash != hash && !entry.cleanup_hash.is_empty() {
            entry.cleanup_previous.retain(|old| old != hash);
            entry
                .cleanup_previous
                .insert(0, std::mem::take(&mut entry.cleanup_hash));
        }
        entry.cleanup_hash = hash.to_string();
        entry.approved_at_ms = now_ms();
    }

    /// Seed split approvals from whole-project trust, exactly once:
    /// only when this project has no hash approval in either half yet
    /// does `project_trusted` record the current setup and cleanup
    /// hashes as approved. Idempotent — once an entry exists (seeded
    /// here or approved in the review dialog) this never re-seeds, so
    /// later content edits re-ask instead of being silently trusted.
    /// Returns `(setup_ok, cleanup_ok, seeded)`.
    pub(super) fn trust_or_seed(
        &mut self,
        main: &str,
        setup: &str,
        cleanup: &str,
        whole: &str,
        project_trusted: bool,
    ) -> (bool, bool, bool) {
        let has_entry = self
            .repos
            .get(main)
            .is_some_and(|entry| entry.has_approval());
        if has_entry || !project_trusted {
            return (
                self.is_trusted(main, setup, whole),
                self.is_cleanup_trusted(main, cleanup, whole),
                false,
            );
        }
        let entry = self.repos.entry(main.to_string()).or_default();
        entry.hash = setup.to_string();
        entry.cleanup_hash = cleanup.to_string();
        entry.split = true;
        entry.approved_at_ms = now_ms();
        self.dismissed.remove(main);
        (true, true, true)
    }

    pub(super) fn is_folder_trusted(&self, key: &str, setup: &str, whole: &str) -> bool {
        self.folders
            .get(key)
            .is_some_and(|entry| entry.setup_ok(setup, whole))
    }

    pub(super) fn trust_folder(&mut self, key: &str, hash: &str) {
        let entry = self.folders.entry(key.to_string()).or_default();
        entry.split = true;
        if entry.hash != hash && !entry.hash.is_empty() {
            entry.previous.retain(|old| old != hash);
            entry.previous.insert(0, std::mem::take(&mut entry.hash));
        }
        entry.hash = hash.to_string();
        entry.approved_at_ms = now_ms();
        self.dismissed.remove(key);
    }

    pub(super) fn is_folder_cleanup_trusted(&self, key: &str, cleanup: &str, whole: &str) -> bool {
        self.folders
            .get(key)
            .is_some_and(|entry| entry.cleanup_ok(cleanup, whole))
    }

    pub(super) fn trust_folder_cleanup(&mut self, key: &str, hash: &str) {
        let entry = self.folders.entry(key.to_string()).or_default();
        entry.split = true;
        if entry.cleanup_hash != hash && !entry.cleanup_hash.is_empty() {
            entry.cleanup_previous.retain(|old| old != hash);
            entry
                .cleanup_previous
                .insert(0, std::mem::take(&mut entry.cleanup_hash));
        }
        entry.cleanup_hash = hash.to_string();
        entry.approved_at_ms = now_ms();
    }

    pub(super) fn is_dismissed(&self, main: &str, hash: &str) -> bool {
        self.dismissed
            .get(main)
            .is_some_and(|hashes| hashes.iter().any(|seen| seen == hash))
    }

    pub(super) fn dismiss(&mut self, main: &str, hash: &str) {
        let hashes = self.dismissed.entry(main.to_string()).or_default();
        if !hashes.iter().any(|seen| seen == hash) {
            hashes.push(hash.to_string());
        }
    }

    /// Forget every dismissal for `main`, so its card shows again.
    pub(super) fn undismiss(&mut self, main: &str) {
        self.dismissed.remove(main);
    }
}

/// The main checkout a worktree belongs to (the worktree itself for a
/// plain checkout): the key trust is recorded under.
pub(super) fn main_key(worktree: &Path) -> PathBuf {
    main_checkout_of(worktree).unwrap_or_else(|| worktree.to_path_buf())
}

pub(super) fn main_id(main: &Path) -> String {
    main.to_string_lossy().into_owned()
}

/// The original whole-project trust (either the worktree or its main
/// checkout trusted in the workspace trust store).
pub(super) fn project_trusted(worktree: &Path, main: &Path) -> bool {
    let store = super::super::trust_store::WorkspaceTrustStore::load();
    store.is_trusted(worktree) || store.is_trusted(main)
}

/// The trust key for an anchor folder's setup on this machine:
/// execution host (`local` — remote execution hosts are out of scope)
/// plus the anchor path. The same content at a different anchor, or
/// changed content at the same anchor, is a different approval.
pub(crate) fn folder_trust_key(anchor: &Path) -> String {
    let canonical = anchor
        .canonicalize()
        .unwrap_or_else(|_| anchor.to_path_buf());
    format!("local:{}", canonical.display())
}

/// Whether this exact anchor-setup content was approved for this
/// anchor on this machine: folder-keyed hash approval, or the same
/// hash approved under the anchor's repo key. Whole-folder trust does
/// NOT carry over — anchor scripts are folder-supplied code, so only
/// an exact-content approval (or the config's run-by-default policy,
/// checked by callers) lets them run.
pub(crate) fn folder_config_trusted(anchor: &Path, config: &WorkspaceConfig) -> bool {
    let (setup, whole) = (setup_hash(config), config_hash(config));
    let trusted = TrustedConfigs::load();
    let canonical = anchor
        .canonicalize()
        .unwrap_or_else(|_| anchor.to_path_buf());
    trusted.is_folder_trusted(&folder_trust_key(anchor), &setup, &whole)
        || trusted.is_trusted(&main_id(&canonical), &setup, &whole)
}

/// Resolve `(setup_ok, cleanup_ok)` for a worktree's content against
/// `store`, seeding both split hashes from whole-project trust on
/// first encounter (see `TrustedConfigs::trust_or_seed`). `persist`
/// records a seeding; when it cannot, this fails closed to
/// `(false, false)` — untrusted content must never present as
/// trusted merely because the write failed. Once seeded (or
/// review-approved) only the exact hashes gate, so edited content
/// re-asks even though the project stays trusted whole.
pub(super) fn resolve_setup_trust(
    store: &mut TrustedConfigs,
    main: &str,
    config: &WorkspaceConfig,
    project_trusted: bool,
    persist: &dyn Fn(&TrustedConfigs) -> bool,
) -> (bool, bool) {
    let (setup, cleanup, whole) = (
        setup_hash(config),
        cleanup_hash(config),
        config_hash(config),
    );
    let (setup_ok, cleanup_ok, seeded) =
        store.trust_or_seed(main, &setup, &cleanup, &whole, project_trusted);
    if seeded && !persist(store) {
        return (false, false);
    }
    (setup_ok, cleanup_ok)
}

/// Load the trust store, seed from whole-project trust when that is
/// the only trust this project has, and report `(setup_ok,
/// cleanup_ok)` for `config` on the (possibly updated) store.
pub(super) fn seeded_trust_for(
    worktree: &Path,
    main: &Path,
    config: &WorkspaceConfig,
    store: &mut TrustedConfigs,
) -> (bool, bool) {
    let trusted = project_trusted(worktree, main);
    resolve_setup_trust(store, &main_id(main), config, trusted, &|store| {
        store.save()
    })
}

/// Whether this exact setup content was approved: split setup-hash
/// approval (or a pre-split whole-config approval of this content).
/// A whole-project-trusted project with no hash approval yet has its
/// current hashes seeded from that trust (persisted, or this fails
/// closed); after that, only the exact hash gates.
pub(crate) fn config_is_trusted(worktree: &Path, config: &WorkspaceConfig) -> bool {
    let main = main_key(worktree);
    seeded_trust_for(worktree, &main, config, &mut TrustedConfigs::load()).0
}

/// Whether this exact cleanup content was approved (split cleanup
/// hash or a pre-split whole-config approval), with the same
/// one-time seeding from whole-project trust as setup.
pub(super) fn cleanup_content_trusted(worktree: &Path, config: &WorkspaceConfig) -> bool {
    let main = main_key(worktree);
    seeded_trust_for(worktree, &main, config, &mut TrustedConfigs::load()).1
}

/// The policy helpers: `run-by-default` lets setup run without a
/// content approval; `skip-by-default` never runs it automatically
/// (it can still be run by hand after review).
pub(super) fn policy_runs_by_default(config: &WorkspaceConfig) -> bool {
    config.setup_policy.as_deref() == Some("run-by-default")
}

pub(super) fn policy_skips_by_default(config: &WorkspaceConfig) -> bool {
    config.setup_policy.as_deref() == Some("skip-by-default")
}

/// Whether this content may run setup without a fresh approval:
/// hash-trusted, project-trusted, or the config says run by default.
pub(super) fn setup_auto_allowed(worktree: &Path, config: &WorkspaceConfig) -> bool {
    policy_runs_by_default(config) || config_is_trusted(worktree, config)
}

pub(super) fn policy_asks(config: &WorkspaceConfig) -> bool {
    // Absent policy is the historical default: ask.
    !policy_runs_by_default(config) && !policy_skips_by_default(config)
}

/// The cleanup gate at deletion time: cleanup content only (the
/// setup policy does not apply to teardown, and approving setup
/// does not approve changed cleanup steps).
pub(crate) fn cleanup_trusted(worktree: &Path, config: &WorkspaceConfig) -> bool {
    cleanup_content_trusted(worktree, config)
}
