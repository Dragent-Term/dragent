//! Questions with more to answer than yes or no: the agent's own
//! multiple-choice questions, and what an MCP server asks through it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// What there is to fill in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Form {
    /// Who asks, when it isn't the agent itself (an MCP server's name).
    pub from: Option<String>,
    pub message: String,
    pub fields: Vec<Field>,
    /// A page to open instead: signing in to a service.
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    /// Names it in the answers.
    pub id: String,
    /// A word or two ("Colour").
    pub title: String,
    pub question: String,
    pub options: Vec<FieldOption>,
    /// Several options may be chosen.
    pub many: bool,
    /// An answer in the person's own words is welcome.
    pub other: bool,
    /// A password or key: never shown, saved or logged.
    pub secret: bool,
    pub required: bool,
    pub kind: FieldKind,
}

/// What the answer must read as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    #[default]
    Text,
    Number,
    YesNo,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldOption {
    /// What is sent back.
    pub value: String,
    pub label: String,
    pub about: String,
}

/// The person's answers, by [`Field::id`].
pub type Answers = BTreeMap<String, Vec<String>>;

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn labelled(value: &Value) -> Vec<FieldOption> {
    list(value, "options")
        .map(|o| FieldOption { value: text(o, "label"), label: text(o, "label"), about: text(o, "description") })
        .collect()
}

/// Claude Code's `AskUserQuestion`.
pub(crate) fn claude_questions(input: &Value) -> Form {
    let fields = list(input, "questions")
        .map(|q| Field {
            id: text(q, "question"),
            title: text(q, "header"),
            question: text(q, "question"),
            options: labelled(q),
            many: flag(q, "multiSelect"),
            other: true,
            required: true,
            ..Field::default()
        })
        .collect();
    Form { fields, ..Form::default() }
}

/// Its input again, with the answers in it.
pub(crate) fn claude_answered(input: &Value, answers: &Answers) -> Value {
    let mut input = input.clone();
    input["answers"] = answers.iter().map(|(id, chosen)| (id.clone(), json!(chosen.join(", ")))).collect::<Map<_, _>>().into();
    input
}

/// Codex's `item/tool/requestUserInput`.
pub(crate) fn codex_questions(params: &Value) -> Form {
    let fields = list(params, "questions")
        .map(|q| {
            let options = labelled(q);
            Field {
                id: text(q, "id"),
                title: text(q, "header"),
                question: text(q, "question"),
                other: flag(q, "isOther") || options.is_empty(),
                options,
                secret: flag(q, "isSecret"),
                required: true,
                ..Field::default()
            }
        })
        .collect();
    Form { fields, ..Form::default() }
}

pub(crate) fn codex_answered(answers: &Answers) -> Value {
    let answers: Map<String, Value> =
        answers.iter().map(|(id, chosen)| (id.clone(), json!({"answers": chosen}))).collect();
    json!({ "answers": answers })
}

/// What an MCP server asks: a page to open, or a flat JSON schema to fill in.
pub(crate) fn elicitation(from: String, params: &Value, schema: &str) -> Form {
    let url = Some(text(params, "url")).filter(|url| url.starts_with("https://") || url.starts_with("http://"));
    let schema = params.get(schema).unwrap_or(&Value::Null);
    let required: Vec<&str> = list(schema, "required").filter_map(Value::as_str).collect();
    let fields = schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, field)| {
            let items = field.get("items");
            let choices = items.unwrap_or(field);
            let titled = ["oneOf", "anyOf"].iter().flat_map(|key| list(choices, key)).map(|o| FieldOption {
                value: text(o, "const"),
                label: text(o, "title"),
                about: String::new(),
            });
            let names: Vec<&str> = list(choices, "enumNames").filter_map(Value::as_str).collect();
            let plain = list(choices, "enum").filter_map(Value::as_str).enumerate().map(|(at, value)| FieldOption {
                value: value.into(),
                label: names.get(at).copied().unwrap_or(value).into(),
                about: String::new(),
            });
            let title = Some(text(field, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| id.clone());
            let kind = match text(field, "type").as_str() {
                "number" | "integer" => FieldKind::Number,
                "boolean" => FieldKind::YesNo,
                _ => FieldKind::Text,
            };
            let options: Vec<FieldOption> = titled.chain(plain).collect();
            Field {
                id: id.clone(),
                title,
                question: text(field, "description"),
                many: items.is_some(),
                other: options.is_empty() && kind != FieldKind::YesNo,
                options,
                secret: text(field, "format") == "password",
                required: required.contains(&id.as_str()),
                kind,
            }
        })
        .collect();
    Form { from: Some(from).filter(|f| !f.is_empty()), message: text(params, "message"), fields, url }
}

/// The answers as the schema's own types.
pub(crate) fn elicited(form: &Value, schema: &str, answers: &Answers) -> Value {
    let asked = elicitation(String::new(), form, schema);
    let content: Map<String, Value> = asked
        .fields
        .iter()
        .filter_map(|field| {
            let chosen = answers.get(&field.id)?;
            let first = chosen.first().map(String::as_str).unwrap_or_default();
            let value = match field.kind {
                _ if field.many => json!(chosen),
                FieldKind::YesNo => json!(first == "true"),
                FieldKind::Number => match first.parse::<i64>() {
                    Ok(whole) => json!(whole),
                    Err(_) => json!(first.parse::<f64>().ok()?),
                },
                FieldKind::Text => json!(first),
            };
            Some((field.id.clone(), value))
        })
        .collect();
    json!({"action": "accept", "content": content})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers(list: &[(&str, &[&str])]) -> Answers {
        list.iter().map(|(id, chosen)| (id.to_string(), chosen.iter().map(|c| c.to_string()).collect())).collect()
    }

    #[test]
    fn claude_questions_are_answered_by_their_words() {
        let input = json!({"questions": [
            {"question": "Which colour?", "header": "Colour", "multiSelect": false, "options": [{"label": "Red", "description": "Warm"}]},
            {"question": "Which fruits?", "header": "Fruits", "multiSelect": true, "options": [{"label": "Apple"}, {"label": "Pear"}]},
        ]});
        let form = claude_questions(&input);
        assert_eq!((form.fields[0].title.as_str(), form.fields[0].options[0].about.as_str()), ("Colour", "Warm"));
        assert!(!form.fields[0].many && form.fields[1].many && form.fields[1].other);
        let answered = claude_answered(&input, &answers(&[("Which colour?", &["Red"]), ("Which fruits?", &["Apple", "Pear"])]));
        assert_eq!(answered["answers"], json!({"Which colour?": "Red", "Which fruits?": "Apple, Pear"}));
        assert_eq!(answered["questions"], input["questions"]);
    }

    #[test]
    fn codex_questions_keep_secrets_marked() {
        let form = codex_questions(&json!({"questions": [
            {"id": "key", "header": "Key", "question": "Your key?", "isSecret": true, "options": null},
        ]}));
        assert!(form.fields[0].secret && form.fields[0].other);
        assert_eq!(codex_answered(&answers(&[("key", &["k"])])), json!({"answers": {"key": {"answers": ["k"]}}}));
    }

    #[test]
    fn a_servers_schema_is_answered_in_its_own_types() {
        let params = json!({"message": "Set it up", "requestedSchema": {"type": "object", "required": ["name"], "properties": {
            "name": {"type": "string", "title": "Name"},
            "count": {"type": "integer"},
            "on": {"type": "boolean"},
            "size": {"type": "string", "enum": ["s", "l"], "enumNames": ["Small", "Large"]},
            "tags": {"type": "array", "items": {"anyOf": [{"const": "a", "title": "A"}]}},
        }}});
        let form = elicitation("Linear".into(), &params, "requestedSchema");
        let field = |id: &str| form.fields.iter().find(|f| f.id == id).unwrap();
        assert!(field("name").required && !field("count").required);
        assert_eq!(field("size").options[1].label, "Large");
        assert!(field("tags").many);
        let sent = answers(&[("name", &["Web"]), ("count", &["3"]), ("on", &["true"]), ("size", &["l"]), ("tags", &["a"])]);
        assert_eq!(
            elicited(&params, "requestedSchema", &sent),
            json!({"action": "accept", "content": {"name": "Web", "count": 3, "on": true, "size": "l", "tags": ["a"]}})
        );
    }

    #[test]
    fn only_web_addresses_are_offered_to_open() {
        let url = |url: &str| elicitation("x".into(), &json!({"message": "m", "url": url}), "requestedSchema").url;
        assert!(url("https://example.com/login").is_some());
        assert!(url("file:///etc/passwd").is_none());
        assert!(url("javascript:alert(1)").is_none());
    }
}
