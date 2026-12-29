use super::*;

fn snapshot() -> MachineSnapshot {
    let work = uuid::Uuid::from_u128(2);
    MachineSnapshot {
        profiles: vec![AccountProfileView {
            id: work,
            provider: "claude".into(),
            label: crate::i18n::translate("settings.agent_accounts.work", "Work").into(),
            instance_id: "claude_work".into(),
            ..AccountProfileView::default()
        }],
        installed: vec!["claude".into(), "codex".into()],
        identities: vec![
            AccountIdentityView {
                target: Some(work),
                provider: "claude".into(),
                signed_in: true,
                email: Some("me@example.com".into()),
                plan: Some("max".into()),
                ..AccountIdentityView::default()
            },
            AccountIdentityView {
                provider: "claude".into(),
                ..AccountIdentityView::default()
            },
            AccountIdentityView {
                provider: "codex".into(),
                error: Some(dragent_host::development::CLI_UNAVAILABLE.into()),
                ..AccountIdentityView::default()
            },
        ],
        ..MachineSnapshot::default()
    }
}

#[test]
fn status_headlines_follow_the_account() {
    let _guard = crate::i18n::test_lock().lock().unwrap();
    crate::i18n::set_main_ui_language("en");
    let mut s = snapshot();
    let work = AccountRef::Profile(uuid::Uuid::from_u128(2));
    assert_eq!(
        account_status(&s, &work, None),
        (Tone::Ready, "Signed in locally".into())
    );
    let system = AccountRef::System("claude".into());
    assert_eq!(
        account_status(&s, &system, None),
        (Tone::Warning, "Not authenticated".into())
    );
    assert!(needs_sign_in(&s, &system));
    assert!(!needs_sign_in(&s, &work));
    let codex = AccountRef::System("codex".into());
    assert_eq!(account_status(&s, &codex, None).1, "Unavailable");
    // Not installed here: unavailable; while the list loads: checking.
    assert_eq!(
        account_status(&s, &AccountRef::System("grok".into()), None).1,
        "Unavailable"
    );
    s.loading = true;
    assert_eq!(
        account_status(&s, &AccountRef::System("grok".into()), None).1,
        "Checking account status"
    );
    s.loading = false;
    s.profiles[0].enabled = false;
    assert_eq!(
        account_status(&s, &work, None),
        (Tone::Idle, "Disabled".into())
    );
    assert!(!needs_sign_in(&s, &work));
}

#[test]
fn providers_list_default_first_then_by_name() {
    let mut s = snapshot();
    s.profiles.push(AccountProfileView {
        id: uuid::Uuid::from_u128(3),
        provider: "claude".into(),
        label: crate::i18n::translate("settings.agent_accounts.alpha", "Alpha").into(),
        instance_id: "claude_alpha".into(),
        ..AccountProfileView::default()
    });
    assert_eq!(s.listed(), vec!["claude", "codex"]);
    let accounts = s.accounts_of("claude");
    assert_eq!(accounts[0], AccountRef::System("claude".into()));
    assert_eq!(accounts[1], AccountRef::Profile(uuid::Uuid::from_u128(3)));
    assert_eq!(s.label_of(&accounts[0]), "Claude");
    assert_eq!(s.command_of(&accounts[2]), "claude-work");
    assert!(s.id_taken("claude_work") && s.id_taken("codex") && !s.id_taken("claude_home"));
}

#[test]
fn usage_summary_counts_what_is_left() {
    let usage = dragent_host::agent_usage::Usage {
        provider: "claude".into(),
        account: "system".into(),
        windows: vec![
            dragent_host::agent_usage::Window {
                label: "5h".into(),
                used_percent: 42.0,
                resets_at: None,
            },
            dragent_host::agent_usage::Window {
                label: crate::i18n::translate("settings.agent_accounts.weekly", "Weekly").into(),
                used_percent: 61.0,
                resets_at: Some(10),
            },
            dragent_host::agent_usage::Window {
                label: crate::i18n::translate("settings.agent_accounts.old", "Old").into(),
                used_percent: 61.0,
                resets_at: Some(1),
            },
        ],
        plan: None,
        updated_at: 0,
        note: None,
        lines: Vec::new(),
    };
    assert_eq!(
        usage_summary(&usage, 5).as_deref(),
        Some("5h 58% left · Weekly 39% left · Old 100% left")
    );
}
