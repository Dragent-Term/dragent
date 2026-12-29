//! Filling in an agent's question form: one question at a time, what is
//! picked and typed so far, and what is sent back.

use std::path::PathBuf;

use dragent_host::chat::{Answers, Field, FieldKind, FieldOption, Form};

/// The most files that go with one answer.
pub const MAX_FILES: usize = 10;

/// A file that goes with an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GivenFile {
    pub path: PathBuf,
    pub folder: bool,
    /// Still being written or looked at.
    pub writing: bool,
    /// We wrote this file, so taking it off deletes it.
    pub pasted: bool,
}

impl GivenFile {
    pub fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        name.to_string_lossy().into_owned()
    }
}

/// Whether files can go with the answer. The agent reads them itself; a
/// service that asks through it can't, and takes only what it asked for.
pub fn takes_files(form: &Form, field: &Field) -> bool {
    !cfg!(target_family = "wasm")
        && form.from.is_none()
        && form.url.is_none()
        && field.other
        && !field.secret
        && field.kind == FieldKind::Text
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Given {
    files: Vec<GivenFile>,
    picked: Vec<String>,
    typed: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filling {
    /// The question being answered.
    pub at: usize,
    given: Vec<Given>,
}

/// What `field` can be answered with; yes and no when that is what it asks.
pub fn options(field: &Field) -> Vec<FieldOption> {
    if field.kind != FieldKind::YesNo || !field.options.is_empty() {
        return field.options.clone();
    }
    let option = |value: &str, label| FieldOption {
        value: value.into(),
        label,
        about: String::new(),
    };
    vec![
        option("true", crate::i18n::translate("chat.form.yes", "Yes")),
        option("false", crate::i18n::translate("chat.form.no", "No")),
    ]
}

impl Filling {
    pub fn new(form: &Form) -> Self {
        Filling {
            at: 0,
            given: vec![Given::default(); form.fields.len()],
        }
    }

    pub fn field<'a>(&self, form: &'a Form) -> Option<&'a Field> {
        form.fields.get(self.at)
    }

    pub fn is_picked(&self, value: &str) -> bool {
        self.given
            .get(self.at)
            .is_some_and(|given| given.picked.iter().any(|picked| picked == value))
    }

    pub fn typed(&self) -> &str {
        self.given.get(self.at).map_or("", |given| given.typed.as_str())
    }

    /// Pick option `index` of the current question, or put it back. True when
    /// that settles this question.
    pub fn pick(&mut self, form: &Form, index: usize) -> bool {
        let Some(field) = self.field(form) else { return false };
        let Some(option) = options(field).into_iter().nth(index) else {
            return false;
        };
        let (many, given) = (field.many, &mut self.given[self.at]);
        let had = given.picked.iter().position(|picked| *picked == option.value);
        match had {
            Some(at) if many => {
                given.picked.remove(at);
            }
            _ if many => given.picked.push(option.value),
            _ => {
                given.picked = vec![option.value];
                given.typed.clear();
            }
        }
        !many
    }

    /// The person's own words, instead of a single choice or beside several.
    pub fn write(&mut self, form: &Form, words: &str) {
        let many = self.field(form).is_some_and(|field| field.many);
        if let Some(given) = self.given.get_mut(self.at) {
            given.typed = words.to_string();
            if !many && !words.trim().is_empty() {
                given.picked.clear();
            }
        }
    }

    /// The files with the current answer.
    pub fn files(&self) -> &[GivenFile] {
        self.given.get(self.at).map_or(&[], |given| given.files.as_slice())
    }

    /// The files with question `at`, to change, if it takes any.
    pub fn files_of(&mut self, form: &Form, at: usize) -> Option<&mut Vec<GivenFile>> {
        form.fields.get(at).filter(|field| takes_files(form, field))?;
        Some(&mut self.given.get_mut(at)?.files)
    }

    fn answer(&self, form: &Form, at: usize) -> Option<Vec<String>> {
        let (field, given) = (form.fields.get(at)?, self.given.get(at)?);
        let mut answer = given.picked.clone();
        let typed = given.typed.trim();
        // Spaces may be part of a password.
        let mut words = if field.secret { given.typed.clone() } else { typed.to_string() };
        if !given.files.is_empty() {
            let paths = given.files.iter().map(|file| file.path.display().to_string());
            let paths = paths.collect::<Vec<_>>().join("\n");
            let gap = if typed.is_empty() { "" } else { "\n\n" };
            words = format!("{words}{gap}Attached files:\n{paths}");
        }
        if !words.trim().is_empty() {
            answer.push(words);
        }
        (!answer.is_empty()).then_some(answer)
    }

    fn is_right(&self, form: &Form, at: usize) -> bool {
        if self.given.get(at).is_some_and(|given| given.files.iter().any(|file| file.writing)) {
            return false;
        }
        match (self.answer(form, at), form.fields.get(at)) {
            (Some(answer), Some(field)) if field.kind == FieldKind::Number => {
                answer.iter().all(|words| words.parse::<f64>().is_ok_and(f64::is_finite))
            }
            (None, Some(field)) => !field.required,
            _ => true,
        }
    }

    /// The current question has an answer that can be sent.
    pub fn can_go_on(&self, form: &Form) -> bool {
        self.is_right(form, self.at)
    }

    /// The first question still to be answered.
    pub fn missing(&self, form: &Form) -> Option<usize> {
        (0..form.fields.len()).find(|at| !self.is_right(form, *at))
    }

    pub fn is_last(&self, form: &Form) -> bool {
        self.at + 1 >= form.fields.len()
    }

    /// Everything to send, once nothing is missing.
    pub fn answers(&self, form: &Form) -> Option<Answers> {
        if self.missing(form).is_some() {
            return None;
        }
        let fields = form.fields.iter().enumerate();
        Some(
            fields
                .filter_map(|(at, field)| Some((field.id.clone(), self.answer(form, at)?)))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: &str, options: &[&str], many: bool) -> Field {
        let option = |label: &&str| FieldOption {
            value: label.to_string(),
            label: label.to_string(),
            about: String::new(),
        };
        Field {
            id: id.into(),
            title: id.into(),
            options: options.iter().map(option).collect(),
            many,
            other: true,
            required: true,
            ..Field::default()
        }
    }

    #[test]
    fn own_words_take_the_place_of_a_single_choice_only() {
        let form = Form {
            fields: vec![field("one", &["a", "b"], false), field("many", &["x", "y"], true)],
            ..Form::default()
        };
        let mut filling = Filling::new(&form);
        assert!(filling.pick(&form, 0));
        filling.write(&form, " mine ");
        assert!(!filling.is_picked("a"));
        assert_eq!(filling.answers(&form), None, "the second one is still open");
        assert_eq!(filling.missing(&form), Some(1));
        filling.at = 1;
        assert!(!filling.pick(&form, 0) && !filling.pick(&form, 1));
        filling.write(&form, "z");
        filling.pick(&form, 0);
        let answers = filling.answers(&form).unwrap();
        assert_eq!(answers["one"], ["mine"]);
        assert_eq!(answers["many"], ["y", "z"]);
    }

    #[test]
    fn numbers_must_be_numbers_and_what_is_optional_may_be_left_out() {
        let number = Field { kind: FieldKind::Number, ..field("n", &[], false) };
        let optional = Field { required: false, ..field("o", &[], false) };
        let form = Form { fields: vec![number, optional], ..Form::default() };
        let mut filling = Filling::new(&form);
        filling.write(&form, "three");
        assert!(!filling.can_go_on(&form));
        filling.write(&form, "3");
        assert_eq!(filling.answers(&form).unwrap().len(), 1);
    }

    #[test]
    fn files_go_with_the_answer_they_were_given_to() {
        let form = Form {
            fields: vec![field("one", &["a"], false), field("two", &[], false)],
            ..Form::default()
        };
        let file = |path: &str, writing| GivenFile { path: path.into(), folder: false, writing, pasted: false };
        let mut filling = Filling::new(&form);
        filling.files_of(&form, 0).unwrap().push(file("/w/a.png", true));
        filling.pick(&form, 0);
        assert!(!filling.can_go_on(&form), "it is still being written");
        filling.files_of(&form, 0).unwrap()[0].writing = false;
        assert!(filling.can_go_on(&form));
        filling.at = 1;
        assert!(filling.files().is_empty());
        filling.write(&form, "Like this");
        filling.files_of(&form, 1).unwrap().extend([file("/w/b.rs", false), file("/w/c", false)]);
        let answers = filling.answers(&form).unwrap();
        assert_eq!(answers["one"], ["a", "Attached files:\n/w/a.png"]);
        assert_eq!(answers["two"], ["Like this\n\nAttached files:\n/w/b.rs\n/w/c"]);
    }

    #[test]
    fn a_password_or_a_service_takes_no_files() {
        let secret = Field { secret: true, ..field("key", &[], false) };
        let mut form = Form { fields: vec![secret, field("words", &[], false)], ..Form::default() };
        let mut filling = Filling::new(&form);
        assert!(filling.files_of(&form, 0).is_none());
        assert!(filling.files_of(&form, 1).is_some());
        form.from = Some("github".into());
        assert!(filling.files_of(&form, 1).is_none());
    }

    #[test]
    fn yes_and_no_are_offered_when_that_is_the_question() {
        let form = Form {
            fields: vec![Field { kind: FieldKind::YesNo, ..field("on", &[], false) }],
            ..Form::default()
        };
        let mut filling = Filling::new(&form);
        assert!(filling.pick(&form, 1));
        assert_eq!(filling.answers(&form).unwrap()["on"], ["false"]);
    }
}
