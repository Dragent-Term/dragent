use super::*;

fn labels(windows: &[Window]) -> Vec<&str> {
    windows.iter().map(|w| w.label.as_str()).collect()
}

#[test]
fn opencode_go_keys_come_from_auth_then_the_environment() {
    let auth = json!({
        "opencode-go": { "type": "api", "key": "go-key" },
        "openai": { "type": "oauth", "access": "x", "refresh": "y" }
    });
    assert_eq!(
        opencode_go_key(Some(&auth), Some("env".into())),
        GoKey::Key("go-key".into())
    );
    let without = json!({ "openai": { "type": "oauth", "access": "x" } });
    assert_eq!(
        opencode_go_key(Some(&without), Some(" env ".into())),
        GoKey::Key("env".into())
    );
    assert_eq!(
        opencode_go_key(Some(&without), None),
        GoKey::SignedInWithoutGo
    );
    // An OAuth-shaped Go entry is not an API key.
    let odd = json!({ "opencode-go": { "type": "oauth", "key": "k" } });
    assert_eq!(opencode_go_key(Some(&odd), None), GoKey::SignedInWithoutGo);
    assert_eq!(opencode_go_key(Some(&json!({})), None), GoKey::None);
    assert_eq!(opencode_go_key(None, Some("  ".into())), GoKey::None);
}

#[test]
fn reads_opencode_go_usage() {
    let body = json!({ "usage": {
        "rolling": { "status": "ok", "percent": 0, "resetsAt": "2026-12-11T09:22:50.965Z" },
        "weekly": { "status": "ok", "percent": 25, "resetsAt": "2026-12-14T00:00:00.000Z" },
        "monthly": { "status": "ok", "percent": 21.5, "resetsAt": "2027-01-06T06:43:38.000Z" }
    }});
    let windows = parse_opencode_go(&body);
    assert_eq!(labels(&windows), ["5-hour", "Weekly", "Monthly"]);
    assert_eq!(windows[1].used_percent, 25.0);
    assert_eq!(windows[1].resets_at, Some(1_797_206_400));
    assert_eq!(windows[2].used_percent, 21.5);
    assert!(parse_opencode_go(&json!({ "error": { "type": "EntitlementError" } })).is_empty());
}

#[test]
fn reads_the_copilot_identity_from_its_commented_config() {
    let config = parse_jsonc(
        "// User settings belong in settings.json.\n// This file is managed automatically.\n{\n  \"lastLoggedInUser\": { \"login\": \"octo\", \"host\": \"https://github.com\" }\n}",
    )
    .unwrap();
    assert_eq!(
        copilot_identity(&config),
        Some(("octo".into(), "github.com".into()))
    );
    assert_eq!(copilot_identity(&json!({ "firstLaunchAt": "x" })), None);
    assert!(valid_host("github.com") && valid_host("ghe.example-co.com"));
    assert!(!valid_host("--hostname") && !valid_host("a b") && !valid_host(""));
}

fn copilot_answer(login: &str) -> Value {
    json!({
        "login": login,
        "access_type_sku": "free_limited_copilot",
        "copilot_plan": "individual",
        "quota_reset_date_utc": "2027-01-01T00:00:00.000Z",
        "quota_snapshots": {
            "chat": { "entitlement": 200, "remaining": 150, "percent_remaining": 75.0, "unlimited": false },
            "completions": { "entitlement": 2000, "remaining": 2000, "percent_remaining": 100.0, "unlimited": false },
            "premium_interactions": { "entitlement": 0, "remaining": 0, "percent_remaining": 0.0, "unlimited": false }
        }
    })
}

#[test]
fn reads_copilot_quota_snapshots() {
    let (windows, plan) = parse_copilot(&copilot_answer("octo"));
    // No premium allowance on this plan: not shown as a full meter.
    assert_eq!(labels(&windows), ["Chat", "Completions"]);
    assert_eq!(windows[0].used_percent, 25.0);
    assert_eq!(windows[0].resets_at, Some(1_798_761_600));
    assert_eq!(plan.as_deref(), Some("Free"));
    let pro = json!({ "copilot_plan": "individual", "quota_snapshots": {
        "premium_interactions": { "entitlement": 300, "percent_remaining": 40.0, "unlimited": false },
        "chat": { "unlimited": true, "entitlement": 0 } } });
    let (windows, plan) = parse_copilot(&pro);
    assert_eq!(labels(&windows), ["Premium requests"]);
    assert_eq!(windows[0].used_percent, 60.0);
    assert_eq!(plan.as_deref(), Some("Pro"));
}

#[test]
fn the_copilot_cache_only_serves_the_same_current_account() {
    let now = iso_seconds(Some(&json!("2026-12-10T00:00:00Z"))).unwrap();
    let cache = json!({ "copilotUserCache": {
        "v1:a": { "retrievedAt": "2026-12-09T00:00:00Z", "response": copilot_answer("octo") },
        "v1:b": { "retrievedAt": "2026-12-09T12:00:00Z", "response": copilot_answer("someone-else") },
        "v1:c": { "retrievedAt": "2026-11-01T00:00:00Z", "response": copilot_answer("octo") }
    }});
    let (answer, at) = copilot_cached(&cache, Some("OCTO"), now).unwrap();
    assert_eq!(answer["login"], "octo");
    assert_eq!(at, now - 86_400);
    assert!(copilot_cached(&cache, Some("nobody"), now).is_none());
    // Past its reset date, the cached quota no longer holds.
    let later = iso_seconds(Some(&json!("2027-01-02T00:00:00Z"))).unwrap();
    assert!(copilot_cached(&cache, Some("octo"), later).is_none());
    assert_eq!(
        copilot_cached(&cache, None, now).unwrap().0["login"],
        "someone-else"
    );
}

#[test]
fn reads_jwt_expiry_without_verifying() {
    use base64::Engine as _;
    let claims =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"sub":"u","exp":1800000000}"#);
    assert_eq!(jwt_expiry(&format!("h.{claims}.s")), Some(1_800_000_000));
    assert_eq!(jwt_expiry("not-a-jwt"), None);
}

#[test]
fn cursor_sealed_token_unseals_with_the_safe_storage_password() {
    // Sealed with PBKDF2-HMAC-SHA1("cursor-safe-storage-test-password",
    // "saltysalt", 1003) + AES-128-CBC, space IV, PKCS#7 (openssl-made).
    let sealed = "cursor-safe-storage:v1:djEwNXYNpzRwY0UqSHFasXON7AAhsAx+4jjMWK6PC9URACsaawGt2GBKES3AYUetVjXEZPJ8qiJMJzK/KEdrO2eY3Q==";
    assert_eq!(
        decrypt_cursor_sealed(sealed, "cursor-safe-storage-test-password").as_deref(),
        Some("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.signaturepart")
    );
    assert_eq!(decrypt_cursor_sealed(sealed, "wrong password"), None);
    assert_eq!(decrypt_cursor_sealed("not-sealed", "whatever"), None);
}

#[test]
fn reads_cursor_period_usage() {
    let body = json!({
        "billingCycleStart": "1795513314095",
        "billingCycleEnd": "1798105314095",
        "planUsage": { "totalSpend": 11, "autoPercentUsed": 11, "apiPercentUsed": 0, "totalPercentUsed": 5.5 },
        "displayMessage": "You've used 0% of your included usage"
    });
    let windows = parse_cursor_usage(&body);
    assert_eq!(
        labels(&windows),
        ["Monthly", "Monthly · Auto", "Monthly · Other models"]
    );
    assert_eq!(windows[0].used_percent, 5.5);
    assert_eq!(windows[0].resets_at, Some(1_798_105_314));
    assert!(parse_cursor_usage(&json!({})).is_empty());
}

#[test]
fn reads_antigravity_usage_command_output() {
    let output = json!({
        "status": "SUCCESS", "num_turns": 0,
        "command": { "name": "usage", "data": { "groups": [
            { "name": "Gemini Models", "buckets": [
                { "id": "gemini-5h", "name": "5 Hour Limit Remaining", "window": "5h", "remaining_fraction": 0.75, "reset_time": "2026-12-11T09:00:00Z" },
                { "id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 1, "reset_time": "2026-12-18T04:23:08Z" }
            ]},
            { "name": "Partner Models", "buckets": [
                { "id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.4 }
            ]}
        ]}}
    });
    let windows = parse_agy_usage(&output).unwrap();
    assert_eq!(
        labels(&windows),
        ["5-hour", "Weekly", "Weekly · Partner Models"]
    );
    assert_eq!(windows[0].used_percent, 25.0);
    assert_eq!(windows[1].used_percent, 0.0);
    assert!((windows[2].used_percent - 60.0).abs() < 1e-9);
    // A model turn or a failed sign-in is not a usage reading.
    let turn = json!({ "status": "SUCCESS", "num_turns": 1, "command": { "name": "usage" } });
    assert_eq!(parse_agy_usage(&turn), None);
    assert_eq!(parse_agy_usage(&json!({ "status": "ERROR" })), None);
}

#[test]
fn reads_kimi_usages() {
    let body = json!({
        "usage": { "limit": "100", "used": "40", "resetTime": "2026-12-14T00:00:00Z" },
        "limits": [
            { "window": { "duration": 1, "timeUnit": "TIME_UNIT_DAY" }, "detail": { "limit": 50, "remaining": 50 } },
            { "window": { "duration": 300, "timeUnit": "TIME_UNIT_MINUTE" }, "detail": { "limit": 20, "remaining": 15 } }
        ],
        "usages": { "limit_month_total": { "used_ratio": "0.125", "reset_time": "2027-01-01T00:00:00Z" } }
    });
    let windows = parse_kimi_usage(&body);
    assert_eq!(labels(&windows), ["5-hour", "Weekly", "Monthly"]);
    assert_eq!(windows[0].used_percent, 25.0);
    assert_eq!(windows[1].used_percent, 40.0);
    assert_eq!(windows[2].used_percent, 12.5);
    assert!(parse_kimi_usage(&json!({ "usage": { "limit": 0, "used": 1 } })).is_empty());
}

#[test]
fn picks_xais_own_grok_sign_in() {
    let now = iso_seconds(Some(&json!("2026-12-10T00:00:00Z"))).unwrap();
    let auth = json!({
        "cursor::session": { "key": "c" },
        "https://sso.example.test::client": { "key": "alt", "expires_at": "2026-12-20T00:00:00Z" },
        "https://auth.x.ai::client": { "key": "xai", "user_id": "u1", "expires_at": "2026-12-20T00:00:00Z" }
    });
    assert_eq!(
        grok_session(&auth, now),
        GrokSession::Token {
            key: "xai".into(),
            user_id: Some("u1".into()),
            expires_at: iso_seconds(Some(&json!("2026-12-20T00:00:00Z")))
        }
    );
    // An expired xAI sign-in is kept (to say "refresh it"), not swapped for another issuer.
    let expired = json!({
        "https://auth.x.ai::client": { "key": "xai", "expires_at": "2026-12-09T00:00:00Z" },
        "https://sso.example.test::client": { "key": "alt" }
    });
    let picked = grok_session(&expired, now);
    assert!(
        matches!(&picked, GrokSession::Token { key, .. } if key == "xai") && !picked.fresh(now)
    );
    assert_eq!(
        grok_session(&json!({ "cursor::session": { "key": "c" } }), now),
        GrokSession::CursorOnly
    );
    assert_eq!(
        grok_session(&json!({ "https://auth.x.ai": { "key": "" } }), now),
        GrokSession::None
    );
}

#[test]
fn reads_grok_billing() {
    let body = json!({ "config": {
        "creditUsagePercent": 30,
        "currentPeriod": { "type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2026-12-14T00:00:00Z" },
        "monthlyLimit": { "val": "5000" }, "used": { "val": 1250 },
        "subscriptionTier": "SUBSCRIPTION_TIER_SUPER_GROK"
    }});
    let (windows, plan) = parse_grok_billing(&body);
    assert_eq!(labels(&windows), ["Weekly", "Monthly"]);
    assert_eq!(windows[0].used_percent, 30.0);
    assert_eq!(windows[1].used_percent, 25.0);
    assert_eq!(windows[0].resets_at, Some(1_797_206_400));
    assert_eq!(plan.as_deref(), Some("Super Grok"));
    assert!(parse_grok_billing(&json!({})).0.is_empty());
}

#[test]
fn an_opencode_go_plan_is_found_under_either_name() {
    let key = |name: &str, kind: &str| json!({ name: { "type": kind, "key": "oc_1" } });
    for name in ["opencode-go", "opencode"] {
        assert_eq!(
            opencode_go_key(Some(&key(name, "api")), None),
            GoKey::Key("oc_1".into())
        );
    }
    // Another provider's key is never sent to OpenCode.
    assert_eq!(
        opencode_go_key(Some(&key("anthropic", "api")), None),
        GoKey::SignedInWithoutGo
    );
}
