//! Fast mode, as Codex reports it: each model in `model/list` carries its
//! service tiers (`serviceTiers`, each an `{id, name, description}`), and a
//! turn asks for one with `serviceTierForTurn` — the fast tier's id to go
//! faster, or the word `default` to go at the usual speed.

use serde_json::Value;

fn field<'a>(tier: &'a Value, key: &str) -> Option<&'a str> {
    tier.get(key).and_then(Value::as_str)
}

/// The id of `model`'s fast tier, when it offers one.
pub(super) fn tier_id(model: &Value) -> Option<String> {
    let tiers = model.get("serviceTiers").and_then(Value::as_array);
    let fast = tiers.into_iter().flatten().find(|tier| {
        field(tier, "id").is_some_and(|id| id.eq_ignore_ascii_case("fast"))
            || field(tier, "name").is_some_and(|name| name.eq_ignore_ascii_case("fast"))
    });
    if let Some(tier) = fast {
        return field(tier, "id").map(str::to_string);
    }
    model
        .get("additionalSpeedTiers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|tier| tier.eq_ignore_ascii_case("fast"))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_fast_tier_is_found_by_id_or_name() {
        let by_id = json!({"serviceTiers": [{"id": "default", "name": "Default"}, {"id": "fast", "name": "Fast"}]});
        assert_eq!(tier_id(&by_id).as_deref(), Some("fast"));
        let by_name = json!({"serviceTiers": [{"id": "priority", "name": "Fast"}]});
        assert_eq!(tier_id(&by_name).as_deref(), Some("priority"));
        let legacy = json!({"additionalSpeedTiers": ["fast"]});
        assert_eq!(tier_id(&legacy).as_deref(), Some("fast"));
        assert_eq!(tier_id(&json!({"serviceTiers": []})), None);
        assert_eq!(tier_id(&json!({})), None);
    }
}
