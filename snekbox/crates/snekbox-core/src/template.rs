use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

fn placeholder_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*([\w.-]+)\s*\}\}").unwrap())
}

pub fn render_template(input: &str, variables: &Value) -> String {
    placeholder_regex()
        .replace_all(input, |caps: &regex::Captures| {
            let key = &caps[1];
            let mut current = Some(variables);
            for part in key.split('.') {
                current = match current {
                    Some(Value::Object(map)) => map.get(part),
                    _ => None,
                };
            }
            match current {
                Some(Value::String(s)) => s.replace('\\', "/"),
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::Bool(b)) => b.to_string(),
                Some(Value::Null) | None => String::new(),
                Some(other) => other.to_string().replace('\\', "/"),
            }
        })
        .into_owned()
}

pub fn render_json(value: &Value, variables: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(render_template(s, variables)),
        Value::Array(items) => Value::Array(items.iter().map(|i| render_json(i, variables)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), render_json(v, variables)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_placeholders_and_normalizes_slashes() {
        let vars = json!({
            "root": "D:\\SnekBox",
            "port": 8080,
            "nested": { "name": "shop" }
        });
        let out = render_template("dir={{root}}/www/{{ nested.name }}:{{port}}", &vars);
        assert_eq!(out, "dir=D:/SnekBox/www/shop:8080");
    }

    #[test]
    fn missing_placeholder_becomes_empty() {
        let vars = json!({ "a": "ok" });
        assert_eq!(render_template("x={{missing}}-{{a}}", &vars), "x=-ok");
    }
}
