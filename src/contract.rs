//! The keys of a contract for an input or an answer: `name`, or `name:type`.
//!
//! An agent's definition and a skill's manifest name the keys an objective's input holds and the
//! keys its answer holds. A key may ask a type: `fields:number`. The rule is here once, for the
//! four places that check it.

use serde_json::{Map, Value};

/// The types a key may ask.
pub(crate) const TYPES: [&str; 5] = ["string", "number", "boolean", "array", "object"];

/// The name of a key and the type it asks, if it asks one.
pub(crate) fn parts(key: &str) -> (&str, Option<&str>) {
    match key.split_once(':') {
        Some((name, kind)) => (name, Some(kind)),
        None => (key, None),
    }
}

/// Whether `key` is a name of 1 to 40 of a-z, 0-9 and _, alone or followed by `:` and one of
/// [`TYPES`].
pub(crate) fn valid(key: &str) -> bool {
    let (name, kind) = parts(key);
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && kind.is_none_or(|kind| TYPES.contains(&kind))
}

/// What `object` lacks of `keys`: the name of each key that is not there, and `name (not a
/// type)` for each that is there with a value of another type. No object lacks every key.
pub(crate) fn lacking(keys: &[String], object: Option<&Map<String, Value>>) -> Vec<String> {
    keys.iter()
        .filter_map(|key| {
            let (name, kind) = parts(key);
            match (object.and_then(|o| o.get(name)), kind) {
                (None, _) => Some(name.to_owned()),
                (Some(_), None) => None,
                (Some(value), Some(kind)) => {
                    let is = match kind {
                        "string" => value.is_string(),
                        "number" => value.is_number(),
                        "boolean" => value.is_boolean(),
                        "array" => value.is_array(),
                        "object" => value.is_object(),
                        _ => false,
                    };
                    (!is).then(|| format!("{name} (not {kind})"))
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_key_is_a_name_alone_or_with_one_of_the_types() {
        for good in [
            "title",
            "fields_2",
            "fields:number",
            "done:boolean",
            "rows:array",
            "window:object",
            "note:string",
        ] {
            assert!(valid(good), "{good}");
        }
        for bad in [
            "",
            "Title",
            "a key",
            "fields:int",
            "fields:",
            ":number",
            "a:b:c",
            "fields:Number",
        ] {
            assert!(!valid(bad), "{bad}");
        }
        assert!(!valid(&"k".repeat(41)) && valid(&format!("{}:array", "k".repeat(40))));
    }

    #[test]
    fn a_value_of_another_type_is_lacking_as_a_missing_key_is() {
        let keys: Vec<String> = [
            "title",
            "fields:number",
            "done:boolean",
            "rows:array",
            "window:object",
            "note:string",
        ]
        .map(String::from)
        .to_vec();
        let whole = json!({ "title": 7, "fields": 2.5, "done": false, "rows": [], "window": {}, "note": "" });
        assert_eq!(lacking(&keys, whole.as_object()), Vec::<String>::new());
        let wrong = json!({ "title": null, "fields": "2", "done": 0, "rows": {}, "note": "x" });
        assert_eq!(
            lacking(&keys, wrong.as_object()),
            [
                "fields (not number)",
                "done (not boolean)",
                "rows (not array)",
                "window"
            ]
        );
        assert_eq!(
            lacking(&keys, None),
            ["title", "fields", "done", "rows", "window", "note"]
        );
        assert_eq!(lacking(&[], None), Vec::<String>::new());
    }
}
