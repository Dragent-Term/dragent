//! Launch environments resolved from a machine, kept briefly so a launch
//! that already asked the machine doesn't ask again.
//!
//! Resolving an account's launch environment is two RPCs to the machine
//! (`Environment`, then `Accounts/LaunchEnv`). The answer only changes when
//! accounts change or the machine reconnects, so it is cached per (machine,
//! provider, account selection) for a short while and dropped early on
//! either event.

use dragent_host::agent_accounts::{LaunchEnv, Selection};
use std::collections::HashMap;
use std::time::Duration;
use web_time::Instant;

/// How long a resolved environment is trusted. Account edits and machine
/// reconnects clear it earlier.
pub(crate) const TTL: Duration = Duration::from_secs(120);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    machine_id: String,
    provider: String,
    selection: String,
}

fn key(machine_id: &str, provider: &str, selection: &Selection) -> Key {
    Key {
        machine_id: machine_id.to_string(),
        provider: provider.to_string(),
        selection: match selection {
            Selection::Inherit => "inherit".to_string(),
            Selection::System => "system".to_string(),
            Selection::Profile(id) => id.to_string(),
        },
    }
}

/// One short-lived answer per launch environment, keyed by what it was
/// resolved for.
#[derive(Default)]
pub(crate) struct LaunchEnvCache {
    entries: HashMap<Key, (Instant, LaunchEnv)>,
}

impl LaunchEnvCache {
    /// The environment resolved for this selection, while it is still fresh.
    pub(crate) fn get(
        &self,
        machine_id: &str,
        provider: &str,
        selection: &Selection,
    ) -> Option<LaunchEnv> {
        self.entries
            .get(&key(machine_id, provider, selection))
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, env)| env.clone())
    }

    /// Remember a resolved environment, dropping expired answers first.
    pub(crate) fn insert(
        &mut self,
        machine_id: &str,
        provider: &str,
        selection: &Selection,
        env: LaunchEnv,
    ) {
        self.entries.retain(|_, (at, _)| at.elapsed() < TTL);
        self.entries
            .insert(key(machine_id, provider, selection), (Instant::now(), env));
    }

    /// Accounts on `machine_id` changed: everything resolved there is stale.
    pub(crate) fn clear_machine(&mut self, machine_id: &str) {
        self.entries
            .retain(|entry, _| entry.machine_id != machine_id);
    }

    /// A machine reconnected (or the connection set changed): drop it all.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(value: &str) -> LaunchEnv {
        LaunchEnv {
            set: vec![("CLAUDE_CONFIG_DIR".into(), value.into())],
            unset: Vec::new(),
        }
    }

    #[test]
    fn a_resolved_env_is_reused_for_the_same_selection_only() {
        let mut cache = LaunchEnvCache::default();
        let profile = Selection::Profile(uuid::Uuid::new_v4());
        cache.insert("m1", "claude", &profile, env("one"));
        assert_eq!(cache.get("m1", "claude", &profile), Some(env("one")));
        // A different machine, provider or selection is a different answer.
        assert_eq!(cache.get("m2", "claude", &profile), None);
        assert_eq!(cache.get("m1", "codex", &profile), None);
        assert_eq!(cache.get("m1", "claude", &Selection::Inherit), None);
        assert_eq!(cache.get("m1", "claude", &Selection::System), None);
    }

    #[test]
    fn an_expired_env_is_not_reused() {
        let mut cache = LaunchEnvCache::default();
        cache.insert("m1", "claude", &Selection::Inherit, env("old"));
        for (at, _) in cache.entries.values_mut() {
            *at = Instant::now() - TTL;
        }
        assert_eq!(cache.get("m1", "claude", &Selection::Inherit), None);
    }

    #[test]
    fn inserting_prunes_expired_answers() {
        let mut cache = LaunchEnvCache::default();
        cache.insert("m1", "claude", &Selection::Inherit, env("old"));
        for (at, _) in cache.entries.values_mut() {
            *at = Instant::now() - TTL;
        }
        cache.insert("m2", "claude", &Selection::Inherit, env("new"));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(
            cache.get("m2", "claude", &Selection::Inherit),
            Some(env("new"))
        );
    }

    #[test]
    fn clearing_one_machine_keeps_the_others() {
        let mut cache = LaunchEnvCache::default();
        cache.insert("m1", "claude", &Selection::Inherit, env("one"));
        cache.insert("m2", "claude", &Selection::Inherit, env("two"));
        cache.clear_machine("m1");
        assert_eq!(cache.get("m1", "claude", &Selection::Inherit), None);
        assert_eq!(
            cache.get("m2", "claude", &Selection::Inherit),
            Some(env("two"))
        );
        cache.clear();
        assert_eq!(cache.get("m2", "claude", &Selection::Inherit), None);
    }
}
