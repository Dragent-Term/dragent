//! Accounts the person removed while they were still chosen for new work.

use super::{Registry, Selection};

impl Registry {
    /// New work never waits on an account that is gone: a provider's default
    /// goes back to this computer's own login, a project's choice to that
    /// default. Work that was already started on the account keeps naming
    /// it, and is still refused rather than continued on another one.
    pub(super) fn without_gone_choices(mut self) -> Self {
        self.drop_gone_choices();
        self
    }

    pub(super) fn drop_gone_choices(&mut self) {
        let profiles = &self.profiles;
        let there = |choice: &Selection| match choice {
            Selection::Profile(id) => profiles.iter().any(|profile| profile.id == *id),
            _ => true,
        };
        self.defaults.retain(|_, choice| there(choice));
        for choices in self.projects.values_mut() {
            choices.retain(|_, choice| there(choice));
        }
        self.projects.retain(|_, choices| !choices.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Binding, Registry, Selection};
    use std::path::Path;

    const WORK: &str = "11111111-1111-1111-1111-111111111111";
    const GONE: &str = "22222222-2222-2222-2222-222222222222";
    const MACHINE: &str = "33333333-3333-3333-3333-333333333333";

    fn saved(default: &str) -> Registry {
        let chosen = |id: &str| serde_json::json!({"codex": {"kind": "profile", "id": id}});
        serde_json::from_value(serde_json::json!({
            "machine_id": MACHINE,
            "profiles": [{
                "id": WORK, "provider": "codex", "label": "Work",
                "machine_id": MACHINE, "kind": "subscription"
            }],
            "defaults": chosen(default),
            "projects": {"/kept": chosen(WORK), "/lost": chosen(GONE)}
        }))
        .unwrap()
    }

    fn used(registry: &Registry, project: Option<&str>) -> Selection {
        registry
            .resolve("codex", project.map(Path::new), &Selection::Inherit)
            .unwrap()
            .selection
    }

    #[test]
    fn a_default_saved_for_a_removed_account_is_the_computers_own_login() {
        let registry = saved(GONE).migrated();
        assert_eq!(used(&registry, None), Selection::System);
        assert_eq!(used(&registry, Some("/lost")), Selection::System);
        let work = Selection::Profile(WORK.parse().unwrap());
        assert_eq!(used(&registry, Some("/kept")), work);
        assert_eq!(used(&saved(WORK).migrated(), Some("/lost")), work);
    }

    #[test]
    fn removing_the_chosen_account_leaves_a_login_that_works() {
        let mut registry = saved(WORK).migrated();
        let started = registry
            .resolve("codex", None, &Selection::Inherit)
            .unwrap();
        registry.remove(WORK.parse().unwrap()).unwrap();
        assert_eq!(used(&registry, None), Selection::System);
        assert_eq!(used(&registry, Some("/kept")), Selection::System);
        // What runs on the removed account isn't moved to another one.
        assert!(registry.validate(&started).is_err());
        assert!(registry.validate(&Binding::system("codex")).is_ok());
    }
}
