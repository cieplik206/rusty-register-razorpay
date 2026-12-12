//! The plugin's section of the admin panel's configuration (`Sales › Payment Methods › Razorpay`):
//! the fields the built-in method had, under the same codes, so the values shops saved before the
//! method became a plugin load into the form and keep their channels, locales and validation.
//!
//! The core builds its configuration screens, their validation and their search from
//! `config('core')`. [`register`] merges the plugin's section into it once the application boots:
//! a section already there under the same key (a core that still ships the built-in method) is
//! merged with the plugin's, field by field, so the key is listed once whatever the core holds.
//!
//! The form only ever shows what the panel saved, never the `RAZORPAY_*` environment, and declares
//! no keys or secrets of its own.

use rusty_register::support::core::config;
use rusty_register::support::translator;
use serde_json::{Value, json};

use crate::lang;

/// The section's key, as the built-in method had it.
pub const SECTION_KEY: &str = "sales.payment_methods.razorpay";

/// The section the plugin's is shown under, and its own parent.
const PARENTS: [(&str, &str, &str, i64); 2] = [
    (
        "sales",
        "admin::app.configuration.index.sales.title",
        "admin::app.configuration.index.sales.info",
        3,
    ),
    (
        "sales.payment_methods",
        "admin::app.configuration.index.sales.payment-methods.page-title",
        "admin::app.configuration.index.sales.payment-methods.info",
        3,
    ),
];

/// Where the core keeps the labels of its payment methods' settings.
const CORE_LABELS: &str = "admin::app.configuration.index.sales.payment-methods.";

/// Merge the plugin's section into `config('core')`. Calling it again changes nothing.
pub fn register() {
    let current = config::get("core");
    let merged = merged(current, section(&Labels::resolve()));

    if current != Some(&merged) {
        config::set("core", merged);
    }
}

/// How each label reads: the core's translation key while the core has it (so the panel
/// translates it into the admin's locale), else the plugin's own string.
pub struct Labels {
    resolve: Resolver,
}

/// The label of a core key and of the plugin's own string of the same label.
type Resolver = Box<dyn Fn(&str, &str) -> String>;

impl Labels {
    /// The core's keys it translates, else the plugin's strings in the application's locale.
    pub fn resolve() -> Self {
        let fallback = translator::fallback_locale();
        let locale = translator::default_locale();

        Self {
            resolve: Box::new(move |core, own| {
                if !core.is_empty() && translator::has_in(core, &fallback) {
                    core.to_owned()
                } else {
                    lang::get_in(&locale, &format!("app.admin.{own}"))
                }
            }),
        }
    }

    /// Labels given directly, as tests build them.
    pub fn with(resolve: impl Fn(&str, &str) -> String + 'static) -> Self {
        Self {
            resolve: Box::new(resolve),
        }
    }

    /// The label of the core's `payment-methods.{core}` key, or of the plugin's `app.admin.{own}`.
    fn get(&self, core: &str, own: &str) -> String {
        let core = if core.is_empty() {
            String::new()
        } else {
            format!("{CORE_LABELS}{core}")
        };

        (self.resolve)(&core, own)
    }
}

/// The plugin's section: the built-in method's fields under the same names, with the same
/// channels, locales and validation, and the defaults the plugin acts on when nothing is saved.
pub fn section(labels: &Labels) -> Value {
    let label = |core: &str, own: &str| labels.get(core, own);

    json!({
        "key": SECTION_KEY,
        "name": label("razorpay", "section"),
        "info": label("razorpay-info", "section-info"),
        "sort": 2,
        "fields": [
            {
                "name": "active",
                "title": label("status", "status"),
                "info": label("", "status-info"),
                "type": "boolean",
                "default": true,
                "validation": "required",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "title",
                "title": label("title", "title"),
                "type": "text",
                "default": "Razorpay",
                "depends": "active:1",
                "validation": "required_if:active,1",
                "channel_based": true,
                "locale_based": true,
            },
            {
                "name": "description",
                "title": label("description", "description"),
                "type": "textarea",
                "depends": "active:1",
                "validation": "max:200",
                "channel_based": true,
                "locale_based": true,
            },
            {
                "name": "image",
                "title": label("logo", "logo"),
                "type": "image",
                "info": label("logo-information", "logo-information"),
                "depends": "active:1",
                "channel_based": true,
                "locale_based": false,
                "validation": "mimes:bmp,jpeg,jpg,png,webp",
            },
            {
                "name": "merchant_name",
                "title": label("merchant-name", "merchant-name"),
                "type": "text",
                "depends": "active:1",
                "validation": "max:200",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "merchant_desc",
                "title": label("merchant-description", "merchant-description"),
                "type": "textarea",
                "depends": "active:1",
                "validation": "max:200",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "client_id",
                "title": label("client-id", "client-id"),
                "type": "text",
                "info": label("production-mode-info", "production-mode-info"),
                "depends": "active:1",
                "validation": "max:200",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "client_secret",
                "title": label("client-secret", "client-secret"),
                "type": "password",
                "info": label("production-mode-info", "production-mode-info"),
                "depends": "active:1",
                "validation": "max:200",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "sandbox",
                "title": label("sandbox", "sandbox"),
                "type": "boolean",
                "default": true,
                "depends": "active:1",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "test_client_id",
                "title": label("test-client-id", "test-client-id"),
                "type": "text",
                "info": label("test-mode-info", "test-mode-info"),
                "validation": "max:200",
                "depends": "active:1",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "test_client_secret",
                "title": label("test-client-secret", "test-client-secret"),
                "type": "password",
                "info": label("test-mode-info", "test-mode-info"),
                "depends": "active:1",
                "validation": "max:200",
                "channel_based": true,
                "locale_based": false,
            },
            {
                "name": "sort",
                "title": label("sort-order", "sort-order"),
                "type": "number",
                "default": 2,
                "depends": "active:1",
                "validation": "required_if:active,1|integer|min:1",
                "channel_based": true,
                "locale_based": false,
            },
        ],
    })
}

/// `config('core')` with `section` merged in: the sections it is shown under added when missing,
/// and the one section of its key holding the plugin's properties and fields, followed by any
/// field another package added under a name of its own. Every other entry is kept as it is.
pub fn merged(current: Option<&Value>, section: Value) -> Value {
    let mut items = match current {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };

    for (key, name, info, sort) in PARENTS {
        if !items.iter().any(|item| item["key"] == key) {
            items.push(json!({ "key": key, "name": name, "info": info, "sort": sort }));
        }
    }

    let mut found: Option<Value> = None;
    let mut position = None;

    items.retain(|item| {
        if item["key"] != SECTION_KEY {
            return true;
        }

        found = Some(match found.take() {
            Some(first) => merge_section(first, item),
            None => item.clone(),
        });
        false
    });

    if let Some(index) = current
        .and_then(Value::as_array)
        .and_then(|items| items.iter().position(|item| item["key"] == SECTION_KEY))
    {
        position = Some(index.min(items.len()));
    }

    let section = match found {
        Some(existing) => merge_section(existing, &section),
        None => section,
    };

    match position {
        Some(index) => items.insert(index, section),
        None => items.push(section),
    }

    items.into()
}

/// `incoming` over `existing`: its properties win, its fields replace the fields of the same name
/// in its own order, and the fields only `existing` has follow.
fn merge_section(existing: Value, incoming: &Value) -> Value {
    let Value::Object(mut merged) = existing else {
        return incoming.clone();
    };

    let existing_fields = match merged.remove("fields") {
        Some(Value::Array(fields)) => fields,
        _ => Vec::new(),
    };

    if let Value::Object(properties) = incoming {
        for (name, value) in properties {
            if name != "fields" {
                merged.insert(name.clone(), value.clone());
            }
        }
    }

    let mut fields: Vec<Value> = incoming["fields"].as_array().cloned().unwrap_or_default();

    for field in existing_fields {
        let name = &field["name"];
        if !fields.iter().any(|known| known["name"] == *name) {
            fields.push(field);
        }
    }

    merged.insert("fields".to_owned(), Value::Array(fields));

    Value::Object(merged)
}

/// The fields of the plugin's section, by name, for checks and tests.
pub fn field_names(section: &Value) -> Vec<String> {
    section["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| field["name"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> Labels {
        Labels::with(|core, own| {
            if core.is_empty() {
                own.to_owned()
            } else {
                core.to_owned()
            }
        })
    }

    fn core_with(entries: Vec<Value>) -> Value {
        Value::Array(entries)
    }

    fn sections_of(core: &Value) -> Vec<&Value> {
        core.as_array()
            .unwrap()
            .iter()
            .filter(|item| item["key"] == SECTION_KEY)
            .collect()
    }

    #[test]
    fn keeps_the_built_in_methods_field_codes_channels_locales_and_validation() {
        let section = section(&labels());

        assert_eq!(
            field_names(&section),
            [
                "active",
                "title",
                "description",
                "image",
                "merchant_name",
                "merchant_desc",
                "client_id",
                "client_secret",
                "sandbox",
                "test_client_id",
                "test_client_secret",
                "sort",
            ]
        );

        let field = |name: &str| {
            section["fields"]
                .as_array()
                .unwrap()
                .iter()
                .find(|field| field["name"] == name)
                .unwrap()
                .clone()
        };

        assert_eq!(field("title")["locale_based"], true);
        assert_eq!(field("description")["locale_based"], true);
        assert_eq!(field("client_id")["locale_based"], false);
        assert_eq!(field("sort")["validation"], "required_if:active,1|integer|min:1");
        assert_eq!(field("image")["validation"], "mimes:bmp,jpeg,jpg,png,webp");
        assert_eq!(field("client_secret")["type"], "password");
        assert_eq!(field("test_client_secret")["type"], "password");

        for field in section["fields"].as_array().unwrap() {
            assert_eq!(field["channel_based"], true, "{}", field["name"]);
        }
    }

    #[test]
    fn declares_no_keys_or_secrets() {
        let section = section(&labels());

        for field in section["fields"].as_array().unwrap() {
            let name = field["name"].as_str().unwrap();
            if name.contains("client") {
                assert!(field.get("default").is_none(), "{name} has a default");
            }
        }

        let text = section.to_string();
        assert!(!text.contains("rzp_"));
        assert!(!text.contains("TEST_CLIENT"));
    }

    #[test]
    fn adds_the_section_once_under_its_parents_when_the_core_has_none() {
        let core = core_with(vec![
            json!({ "key": "sales", "name": "sales", "sort": 3 }),
            json!({ "key": "sales.payment_methods", "name": "methods", "sort": 3 }),
            json!({ "key": "sales.payment_methods.cashondelivery", "name": "cod", "fields": [] }),
        ]);

        let merged = merged(Some(&core), section(&labels()));

        assert_eq!(sections_of(&merged).len(), 1);
        assert_eq!(merged.as_array().unwrap().len(), 4);
        assert_eq!(merged[2]["key"], "sales.payment_methods.cashondelivery");
    }

    #[test]
    fn adds_missing_parents() {
        let merged = merged(None, section(&labels()));
        let keys: Vec<_> = merged
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["key"].as_str().unwrap())
            .collect();

        assert_eq!(keys, ["sales", "sales.payment_methods", SECTION_KEY]);
    }

    #[test]
    fn merges_with_a_section_the_core_still_ships_in_its_place() {
        let core = core_with(vec![
            json!({ "key": "sales" }),
            json!({ "key": "sales.payment_methods" }),
            json!({ "key": "sales.payment_methods.stripe", "fields": [] }),
            json!({
                "key": SECTION_KEY,
                "name": "old",
                "sort": 9,
                "fields": [
                    { "name": "active", "title": "old", "type": "boolean" },
                    { "name": "extra", "title": "another package's", "type": "text" },
                ],
            }),
            json!({ "key": "sales.payment_methods.payu", "fields": [] }),
        ]);

        let merged = merged(Some(&core), section(&labels()));
        let sections = sections_of(&merged);

        assert_eq!(sections.len(), 1);
        assert_eq!(merged[3]["key"], SECTION_KEY, "the section keeps its place");
        assert_eq!(merged[4]["key"], "sales.payment_methods.payu");

        let section = sections[0];
        assert_eq!(section["sort"], 2);
        let names = field_names(section);
        assert_eq!(names.first().map(String::as_str), Some("active"));
        assert_eq!(names.last().map(String::as_str), Some("extra"));
        assert_eq!(names.iter().filter(|name| *name == "active").count(), 1);
        assert_eq!(section["fields"][0]["title"], format!("{CORE_LABELS}status"));
    }

    #[test]
    fn folds_duplicate_sections_into_one() {
        let core = core_with(vec![
            json!({ "key": "sales" }),
            json!({ "key": "sales.payment_methods" }),
            json!({ "key": SECTION_KEY, "fields": [{ "name": "one" }] }),
            json!({ "key": SECTION_KEY, "fields": [{ "name": "two" }] }),
        ]);

        let merged = merged(Some(&core), section(&labels()));
        let sections = sections_of(&merged);

        assert_eq!(sections.len(), 1);
        let names = field_names(sections[0]);
        assert!(names.contains(&"one".to_owned()) && names.contains(&"two".to_owned()));
    }

    #[test]
    fn merging_again_changes_nothing() {
        let core = core_with(vec![
            json!({ "key": "sales" }),
            json!({ "key": "sales.payment_methods" }),
            json!({ "key": "sales.payment_methods.stripe", "fields": [] }),
        ]);

        let once = merged(Some(&core), section(&labels()));
        let twice = merged(Some(&once), section(&labels()));

        assert_eq!(once, twice);
    }

    #[test]
    fn uses_the_plugins_strings_where_the_core_has_no_label() {
        let labels = Labels::with(|core, own| {
            if core.ends_with(".status") {
                core.to_owned()
            } else {
                format!("own:{own}")
            }
        });
        let section = section(&labels);

        assert_eq!(section["name"], "own:section");
        assert_eq!(section["fields"][0]["title"], format!("{CORE_LABELS}status"));
        assert_eq!(section["fields"][0]["info"], "own:status-info");
        assert_eq!(section["fields"][4]["title"], "own:merchant-name");
    }
}
