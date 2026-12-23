use serde_json::Value;

pub type Rules = &'static [(&'static str, &'static [&'static str])];

pub fn unlisted(rules: Rules, method: &str, params: &Value) -> Option<String> {
    let Some((_, fields)) = rules.iter().find(|(name, _)| *name == method) else {
        return Some(method.to_owned());
    };
    let field = match params {
        Value::Null => None,
        params => beyond(fields, "", params),
    };
    field.map(|field| format!("{method} with {field}"))
}

fn beyond(fields: &[&str], within: &str, value: &Value) -> Option<String> {
    let Some(object) = value.as_object() else {
        return Some(within.trim_end_matches('.').to_owned());
    };
    object.iter().find_map(|(key, value)| {
        let path = format!("{within}{key}");
        if fields.contains(&path.as_str()) {
            return None;
        }
        let inside = format!("{path}.");
        if fields.iter().any(|field| field.starts_with(&inside)) {
            beyond(fields, &inside, value)
        } else {
            Some(path)
        }
    })
}

pub fn unlisted_setting<'a>(settings: &[&str], arguments: &'a [String]) -> Option<&'a str> {
    let is_listed = |pair: &&[String]| match pair {
        [flag, setting] => {
            let name = setting.split_once('=').map(|(name, _)| name);
            flag == "-c" && name.is_some_and(|name| settings.contains(&name))
        }
        _ => false,
    };
    let pair = arguments.chunks(2).find(|pair| !is_listed(pair))?;
    pair.last().map(String::as_str)
}
