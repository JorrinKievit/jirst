//! Checks a document against Atlassian's own schema of the format, from
//! <https://unpkg.com/@atlaskit/adf-schema@57.10.0/dist/json-schema/v1/full.json> (Apache 2.0).

use std::sync::LazyLock;

use serde_json::Value;

static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
    let mut schema: Value = serde_json::from_str(include_str!("adf-schema.json")).unwrap();
    // Confluence takes 1 to 5 columns, measured in block C04. The schema says 2 or 3.
    let columns =
        &mut schema["definitions"]["layoutSection_full_node"]["allOf"][1]["properties"]["content"];
    assert_eq!(columns["maxItems"], 3);
    columns["minItems"] = 1.into();
    columns["maxItems"] = 5.into();
    schema
});

/// Whether it can be in a text.
pub fn is_fine(document: &Value) -> bool {
    fits(document, &SCHEMA["definitions"]["doc_node"]).is_ok()
}

#[track_caller]
pub fn check(document: &Value) {
    if let Err(reason) = fits(document, &SCHEMA["definitions"]["doc_node"]) {
        panic!("Jira wouldn't take this: {reason}\n{document:#}");
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn fits(value: &Value, rule: &Value) -> Result<(), String> {
    if let Some(name) = rule["$ref"].as_str() {
        let name = name.rsplit('/').next().unwrap();
        return fits(value, &SCHEMA["definitions"][name]);
    }
    for rule in list(&rule["allOf"]) {
        fits(value, rule)?;
    }
    if !list(&rule["anyOf"]).is_empty() {
        let mut reasons = Vec::new();
        let any = list(&rule["anyOf"]).iter().any(|rule| {
            let result = fits(value, rule);
            reasons.extend(result.clone().err());
            result.is_ok()
        });
        if !any {
            // The one that got furthest says most.
            let reason = reasons.into_iter().max_by_key(String::len);
            return Err(reason.unwrap_or_default());
        }
    }
    if !list(&rule["enum"]).is_empty() && !list(&rule["enum"]).contains(value) {
        return Err(format!("{value} isn't one of {}", rule["enum"]));
    }
    let is_type = match rule["type"].as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("number") => value.is_number(),
        Some("integer") => value.is_u64() || value.is_i64(),
        Some("boolean") => value.is_boolean(),
        _ => true,
    };
    if !is_type {
        return Err(format!("{value} isn't a {}", rule["type"]));
    }
    if let Some(fields) = value.as_object() {
        for name in list(&rule["required"]) {
            if !fields.contains_key(name.as_str().unwrap()) {
                return Err(format!("{} has no {name}", value["type"]));
            }
        }
        for (name, field) in fields {
            match rule["properties"].get(name) {
                Some(rule) => {
                    fits(field, rule).map_err(|it| format!("{}.{name}: {it}", value["type"]))?;
                }
                None if rule["additionalProperties"] == false => {
                    return Err(format!("{} can't have {name}", value["type"]));
                }
                None => {}
            }
        }
    }
    if let Some(items) = value.as_array() {
        let count = |name: &str| rule[name].as_u64().map(|count| count as usize);
        if count("minItems").is_some_and(|min| items.len() < min)
            || count("maxItems").is_some_and(|max| items.len() > max)
        {
            return Err(format!("{} items", items.len()));
        }
        for (i, item) in items.iter().enumerate() {
            match &rule["items"] {
                Value::Array(rules) => {
                    if let Some(rule) = rules.get(i) {
                        fits(item, rule)?;
                    }
                }
                Value::Null => {}
                rule => fits(item, rule)?,
            }
        }
    }
    let number = value.as_f64();
    let limit = |name: &str| rule[name].as_f64();
    if number.is_some_and(|it| limit("minimum").is_some_and(|min| it < min))
        || number.is_some_and(|it| limit("maximum").is_some_and(|max| it > max))
    {
        return Err(format!("{value} is too small or too large"));
    }
    if limit("minLength")
        .is_some_and(|min| value.as_str().is_some_and(|it| it.len() < min as usize))
    {
        return Err("empty text".into());
    }
    Ok(())
}
