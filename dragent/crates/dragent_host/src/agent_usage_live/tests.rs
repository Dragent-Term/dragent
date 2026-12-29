use super::*;

fn temp_account(name: &str) -> ClaudeAccount {
    let dir = std::env::temp_dir().join(format!("dragent-usage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    ClaudeAccount {
        config_dir: dir.clone(),
        secure_dir: Some(dir.display().to_string()),
        env: AccountEnv::default(),
    }
}

#[test]
fn claude_sign_ins_come_from_files_then_the_item_once() {
    let audited = || {
        crate::secrets::audit_log()
            .iter()
            .filter(|a| a.op == crate::secrets::Op::OtherAppRead)
            .count()
    };
    // A credentials file wins; no Keychain read.
    let filed = temp_account("file");
    std::fs::write(
        filed.config_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"t","scopes":["user:profile"]}}"#,
    )
    .unwrap();
    let before = audited();
    assert_eq!(claude_file_creds(&filed).len(), 1);
    assert_eq!(
        audited(),
        before,
        "a file sign-in must not touch the Keychain"
    );
    // No file: the account's own item (tests never get a value). One that
    // wasn't there is looked for again: the person may sign in any time.
    let item = temp_account("item");
    let service = item.keychain_service();
    assert!(service.starts_with("Claude Code-credentials-"));
    let count = |s: &str| {
        crate::secrets::audit_log()
            .iter()
            .filter(|a| a.service == s)
            .count()
    };
    assert!(claude_item_creds(&item).unwrap().is_none());
    if !cfg!(target_os = "macos") {
        // Only a Mac has the item.
        return;
    }
    let once = count(&service);
    assert!(once >= 1);
    assert!(claude_item_creds(&item).unwrap().is_none());
    assert!(count(&service) > once, "a missing item is not remembered");
    // A found one is kept until refused.
    items().lock().unwrap().insert(
        service.clone(),
        r#"{"claudeAiOauth":{"accessToken":"t"}}"#.into(),
    );
    let found = count(&service);
    assert!(claude_item_creds(&item).unwrap().is_some());
    assert_eq!(count(&service), found, "a found item is read once");
    let old = claude_item_creds(&item).unwrap().unwrap();
    assert!(renewed_item_creds(&item, &old).is_none());
    assert!(count(&service) > found, "a refusal reads it again");
}

#[test]
fn keychain_names_follow_the_config_folder() {
    assert_eq!(claude_keychain_service(None), "Claude Code-credentials");
    // sha256("/tmp/profiles/abc") starts ee03649f.
    assert_eq!(
        claude_keychain_service(Some("/tmp/profiles/abc")),
        "Claude Code-credentials-ee03649f"
    );
}

#[test]
fn keychain_values_decode_as_json_or_hex() {
    let plain = r#"{"claudeAiOauth":{"accessToken":"t"}}"#;
    let hex: String = plain.bytes().map(|b| format!("{b:02x}")).collect();
    assert_eq!(decode_secret_json(plain), decode_secret_json(&hex));
    assert_eq!(
        decode_secret_json(&format!("0x{hex}\n")).unwrap()["claudeAiOauth"]["accessToken"],
        "t"
    );
    assert_eq!(decode_secret_json("abc"), None);
    assert_eq!(decode_secret_json("zz"), None);
}

#[test]
fn claude_sign_ins_read_plan_scope_and_expiry() {
    let doc = json!({ "claudeAiOauth": {
        "accessToken": "a", "refreshToken": "r", "expiresAt": 1_000_000.0,
        "scopes": ["user:inference", "user:profile"],
        "subscriptionType": "max", "rateLimitTier": "default_claude_max_20x"
    }});
    let creds = claude_creds(&doc).unwrap();
    assert!(creds.can_report());
    assert_eq!(creds.plan.as_deref(), Some("Max 20x"));
    assert!(creds.near_expiry(1_000_000 - 20_000));
    assert!(!creds.near_expiry(1_000_000 - 60_000));
    assert!(!creds.near_expiry(0));
    let inference_only =
        json!({ "claudeAiOauth": { "accessToken": "a", "scope": "user:inference" }});
    assert!(!claude_creds(&inference_only).unwrap().can_report());
    assert!(claude_creds(&json!({})).is_none());
    assert_eq!(claude_plan(Some("pro"), None).as_deref(), Some("Pro"));
}

#[test]
fn reads_anthropics_usage_answer() {
    let body = json!({
        "five_hour": { "utilization": 31.0, "resets_at": "2026-12-10T18:00:00+00:00" },
        "seven_day": { "utilization": 64.5, "resets_at": "2026-12-14T09:30:00Z" },
        "seven_day_opus": { "utilization": 12.0, "resets_at": "2026-12-14T09:30:00Z" },
        "seven_day_sonnet": null,
        "limits": [
            { "kind": "weekly_scoped", "percent": 40, "resets_at": "2026-12-14T09:30:00Z",
              "scope": { "model": { "display_name": "Opus" } } },
            { "kind": "something_else", "percent": 99 }
        ],
        "extra_usage": { "is_enabled": true, "used_credits": 1250.0, "monthly_limit": 5000.0 }
    });
    let (windows, lines) = parse_claude_usage(&body);
    let labels: Vec<_> = windows.iter().map(|w| w.label.as_str()).collect();
    assert_eq!(labels, ["5-hour", "Weekly", "Weekly · Opus"]);
    assert_eq!(windows[0].resets_at, Some(1_796_925_600));
    assert_eq!(windows[1].used_percent, 64.5);
    // The scoped row wins over the legacy key for the same model.
    assert_eq!(windows[2].used_percent, 40.0);
    assert_eq!(
        lines,
        [UsageLine {
            label: "Extra usage".into(),
            value: "$12.50 of $50.00".into()
        }]
    );
    assert_eq!(parse_claude_usage(&json!({})).0, []);
}

#[test]
fn reads_codex_rate_limits() {
    let reply = json!({
        "accountId": "acct-1",
        "rateLimits": {
            "primary": { "usedPercent": 22, "windowDurationMins": 300, "resetsAt": 1_765_400_000 },
            "secondary": { "usedPercent": 51.5, "windowDurationMins": 10080, "resetsAt": 1_765_900_000 },
            "planType": "plus",
            "credits": { "hasCredits": true, "unlimited": false, "balance": "120" }
        }
    });
    let (windows, plan, lines) = parse_codex_limits(&reply);
    assert_eq!(plan.as_deref(), Some("Plus"));
    assert_eq!(
        windows[0],
        Window {
            label: "5-hour".into(),
            used_percent: 22.0,
            resets_at: Some(1_765_400_000)
        }
    );
    assert_eq!(windows[1].label, "Weekly");
    assert_eq!(lines[0].value, "120 remaining");
    // A weekly-only plan reports its week in the primary slot.
    let weekly_only = json!({ "rateLimits": {
        "primary": { "usedPercent": 5, "windowDurationMins": 10080 }, "planType": "free" } });
    let (windows, plan, _) = parse_codex_limits(&weekly_only);
    assert_eq!(
        windows.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(),
        ["Weekly"]
    );
    assert_eq!(plan.as_deref(), Some("Free"));
    // The ordinary Codex bucket is preferred over other quotas.
    let buckets = json!({ "rateLimitsByLimitId": { "codex": { "primary": { "usedPercent": 9, "windowDurationMins": 300 } } },
        "rateLimits": { "primary": { "usedPercent": 80, "windowDurationMins": 300 } } });
    assert_eq!(parse_codex_limits(&buckets).0[0].used_percent, 9.0);
}

#[test]
fn codex_logins_tell_chatgpt_from_api_keys() {
    assert_eq!(
        codex_login(Some(
            &json!({ "tokens": { "access_token": "x", "account_id": "a" } })
        )),
        CodexLogin::ChatGpt {
            account_id: Some("a".into())
        }
    );
    assert_eq!(
        codex_login(Some(&json!({ "OPENAI_API_KEY": "sk" }))),
        CodexLogin::ApiKey
    );
    assert_eq!(codex_login(Some(&json!({}))), CodexLogin::None);
    assert_eq!(codex_login(None), CodexLogin::None);
}

#[test]
fn refusals_back_off() {
    assert_eq!(backoff_secs(429, None, 0), 300);
    assert_eq!(backoff_secs(403, None, 0), 60);
    assert_eq!(backoff_secs(429, Some("120"), 0), 120);
    assert_eq!(backoff_secs(429, Some("0"), 0), 300);
    assert_eq!(backoff_secs(429, Some("junk"), 0), 300);
    let at = chrono::DateTime::parse_from_rfc2822("Thu, 10 Dec 2026 12:10:00 +0000")
        .unwrap()
        .timestamp();
    assert_eq!(
        backoff_secs(429, Some("Thu, 10 Dec 2026 12:10:00 GMT"), at - 90),
        90
    );
}

#[test]
fn readings_stay_fresh_and_failures_keep_the_last_good_one() {
    let mut live = Live::default();
    assert!(live.due(1_000));
    let reading = Usage {
        provider: "claude".into(),
        account: "system".into(),
        windows: vec![Window {
            label: "5-hour".into(),
            used_percent: 10.0,
            resets_at: None,
        }],
        plan: Some("Pro".into()),
        updated_at: 1_000,
        note: None,
        lines: Vec::new(),
    };
    live.apply(Outcome::Reading(reading.clone()), 1_000);
    assert!(!live.due(1_000 + FRESH - 1));
    assert!(live.due(1_000 + FRESH));
    live.apply(
        Outcome::Stale {
            note: NOTE_RATE_LIMITED,
            backoff: 300,
        },
        2_000,
    );
    assert_eq!(live.last_good, Some(reading));
    assert_eq!(live.note.as_deref(), Some(NOTE_RATE_LIMITED));
    assert!(!live.due(2_000 + RETRY_AFTER_FAILURE));
    assert!(live.due(2_300));
    live.apply(
        Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        },
        3_000,
    );
    assert!(live.due(3_000 + RETRY_AFTER_FAILURE));
    live.apply(
        Outcome::NoLimits {
            note: Some(NOTE_CLAUDE_SIGN_IN.into()),
            plan: None,
        },
        4_000,
    );
    assert_eq!(live.last_good, None);
    // One check at a time, but one that never comes back is given up on.
    live.checking_since = Some(100_000);
    assert!(!live.due(100_000 + STUCK - 1));
    assert!(live.due(100_000 + STUCK));
    // No provider can put checks off for hours.
    live.apply(
        Outcome::Stale {
            note: NOTE_RATE_LIMITED,
            backoff: 86_400,
        },
        200_000,
    );
    assert!(live.due(200_000 + MAX_BACKOFF));
}

#[cfg(unix)]
#[test]
fn a_helper_left_running_never_hangs_a_check() {
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 30 & echo done; exit 3"]);
    let started = Instant::now();
    let (code, output) = run_for_code(command, Duration::from_secs(10)).unwrap();
    assert_eq!((code, output.as_slice()), (Some(3), &b"done\n"[..]));
    assert!(started.elapsed() < Duration::from_secs(8));
}

/// Real check on this machine, read only: `cargo test -p dragent_host
/// live_limits_on_this_machine -- --ignored --nocapture`. Prints no
/// credentials.
#[test]
#[ignore]
fn live_limits_on_this_machine() {
    claim_due().into_iter().for_each(Due::check);
    for row in crate::agent_usage::accounts() {
        let usage = row.usage.as_ref();
        println!(
            "{} / {} ({}): plan={:?} note={:?}",
            row.provider,
            row.account,
            row.label,
            usage.and_then(|u| u.plan.clone()),
            usage.and_then(|u| u.note.clone()),
        );
        for window in usage.map(|u| u.windows.as_slice()).unwrap_or_default() {
            println!(
                "    {}: {:.0}% used, resets {:?}",
                window.label, window.used_percent, window.resets_at
            );
        }
        for line in usage.map(|u| u.lines.as_slice()).unwrap_or_default() {
            println!("    {}: {}", line.label, line.value);
        }
    }
}

#[test]
fn a_sign_in_must_look_gone_twice_before_its_limits_go() {
    let gone = || Outcome::NoLimits {
        note: None,
        plan: None,
    };
    let check = |known| confirmed("claude", "doubt-test", known, gone());
    assert!(matches!(check(true), Outcome::Stale { .. }));
    assert!(matches!(check(true), Outcome::NoLimits { .. }));
    // Never had limits: nothing to protect.
    assert!(matches!(check(false), Outcome::NoLimits { .. }));
}
