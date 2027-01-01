//! Machine-local provider account management; unrelated to `dragent whoami`.
use super::{absolute, listing, pretty, text, Flags};
use dragent_host::agent_accounts::{self, Registry, Selection};

pub(super) fn run(flags: &Flags) -> Result<String, String> {
    let operation = flags.argument(0).unwrap_or("list");
    let provider = flags.value("agent").map(super::agent_key).transpose()?;
    let id = || {
        flags
            .argument(1)
            .ok_or(crate::i18n::translate(
                "cli.agent-accounts.specify-an-account-id",
                "Specify an account ID",
            ))?
            .parse::<uuid::Uuid>()
            .map_err(|_| {
                crate::i18n::translate(
                    "cli.agent-accounts.invalid-account-id",
                    "Invalid account ID",
                )
            })
    };
    let result = match operation {
        "list" => {
            let registry = Registry::load()?;
            let rows = registry.profiles.iter().filter(|p| provider.as_ref().is_none_or(|key| &p.provider == key)).map(|p| serde_json::json!({"id":p.id,"agent":p.provider,"name":p.label,"kind":p.kind.as_str(),"machine_id":p.machine_id,"status":"Not checked"})).collect();
            let empty = crate::i18n::translate(
                "cli.agent-accounts.no-provider-accounts-yet",
                "No provider accounts yet. Use agents accounts add --agent KEY --name NAME.",
            );
            return Ok(listing(
                flags,
                rows,
                |r| text(r, "id"),
                |r| {
                    format!(
                        "{}\t{}\t{}\t{}",
                        text(r, "id"),
                        text(r, "agent"),
                        text(r, "name"),
                        text(r, "kind")
                    )
                },
                &empty,
            ));
        }
        "capabilities" => {
            let settings = crate::setup::UiSettings::load();
            let rows = crate::workspace::all_definitions(&settings.custom_agents, false).into_iter().filter(|d| provider.as_ref().is_none_or(|p| p == &d.id)).map(|d| serde_json::json!({"agent":d.id,"name":d.name,"capabilities":agent_accounts::capability(&d.id)})).collect();
            let empty = crate::i18n::translate(
                "cli.agent-accounts.no-agents-available",
                "No agents available.",
            );
            return Ok(listing(
                flags,
                rows,
                |r| text(r, "agent"),
                |r| {
                    format!(
                        "{}\t{}",
                        text(r, "agent"),
                        r["capabilities"]["reason"].as_str().unwrap_or_default()
                    )
                },
                &empty,
            ));
        }
        "add" => {
            let provider = provider.as_deref().ok_or(crate::i18n::translate(
                "cli.agent-accounts.specify-agent-key",
                "Specify --agent KEY",
            ))?;
            let name = flags.value("name").ok_or(crate::i18n::translate(
                "cli.agent-accounts.specify-name-name",
                "Specify --name NAME",
            ))?;
            let kind = flags
                .value("kind")
                .map(agent_accounts::CredentialKind::parse)
                .transpose()?
                .unwrap_or_default();
            serde_json::to_value(Registry::update(|r| r.add(provider, name, kind))?).map_err(
                |_| {
                    crate::i18n::translate(
                        "cli.agent-accounts.could-not-serialize-account",
                        "Could not serialize account",
                    )
                },
            )?
        }
        "rename" => {
            Registry::update(|r| {
                r.rename(
                    id()?,
                    flags.value("name").ok_or(crate::i18n::translate(
                        "cli.agent-accounts.specify-name-name-2",
                        "Specify --name NAME",
                    ))?,
                )
            })?;
            serde_json::json!({"renamed":true})
        }
        "remove" => {
            Registry::update(|r| r.remove(id()?))?;
            serde_json::json!({"removed":true,"note":"Native credentials and history retained. New sessions use this computer's own login where the account was chosen. Sessions already started on it are refused."})
        }
        "default" => {
            let provider = provider.as_deref().ok_or(crate::i18n::translate(
                "cli.agent-accounts.specify-agent-key-2",
                "Specify --agent KEY",
            ))?;
            let selection =
                Selection::parse(flags.value("account").ok_or(crate::i18n::translate(
                    "cli.agent-accounts.specify-account-idsysteminherit",
                    "Specify --account ID|system|inherit",
                ))?)?;
            let project = flags.value("project").map(absolute);
            Registry::update(|r| r.set_default(provider, project.as_deref(), selection))?;
            serde_json::json!({"saved":true,"scope":if project.is_some(){"project"}else{"app"}})
        }
        "status" | "login" => {
            let id = id()?;
            let registry = Registry::load()?;
            let profile =
                registry
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or(crate::i18n::translate(
                        "cli.agent-accounts.account-no-longer-exists",
                        "Account no longer exists",
                    ))?;
            let binding = registry.resolve(&profile.provider, None, &Selection::Profile(id))?;
            if operation == "login" {
                if flags.json {
                    return Err(crate::i18n::translate(
                        "cli.agent-accounts.native-login-is-interactive-rerun-with-text",
                        "Native login is interactive; rerun with --text",
                    ));
                }
                let code = agent_accounts::login(id)?;
                if code != 0 {
                    return Err(crate::i18n::translate(
                        "cli.agent-accounts.native-sign-in-did-not-complete",
                        "Native sign-in did not complete",
                    ));
                }
            }
            serde_json::json!({"id":id,"name":profile.label,"status":agent_accounts::status(&binding,std::path::Path::new(&profile.provider))?})
        }
        _ => return Err(crate::i18n::translate(
            "cli.agent-accounts.use-agents-accounts-list",
            "Use agents accounts list, capabilities, add, rename, remove, default, login or status",
        )),
    };
    if flags.json {
        Ok(pretty(result))
    } else if flags.quiet {
        Ok(result
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("ok")
            .into())
    } else {
        Ok(pretty(result))
    }
}
