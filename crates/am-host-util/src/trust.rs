//! Keys a project may set only when the user trusts it: those that make the application start a program or load code.
//! An untrusted project's layer is filtered before it is merged, and the removed keys are reported.

use toml::{Table, Value};

/// The keys of `layer` matching one of `patterns`, each with the value set there, in the order and with the paths of
/// [`untrusted_keys`]; the layer stays as it is. What a person reads before trusting a project.
#[must_use]
pub fn gated_values(layer: &Table, patterns: &[&str]) -> Vec<(String, Value)> {
    take(&mut layer.clone(), patterns)
}

/// Removes from `layer` every key matching one of `patterns` and returns the removed keys' paths, in pattern order and
/// key order within a pattern. A pattern is a dotted path; `*` matches any one key of a table, or every element of an
/// array (reported as `sources[0].ast_grep`).
pub fn untrusted_keys(layer: &mut Table, patterns: &[&str]) -> Vec<String> {
    take(layer, patterns).into_iter().map(|(path, _)| path).collect()
}

/// Takes every matching key out of `layer`, with its value.
fn take(layer: &mut Table, patterns: &[&str]) -> Vec<(String, Value)> {
    let mut removed = Vec::new();
    for pattern in patterns {
        let parts: Vec<&str> = pattern.split('.').collect();
        strip(layer, &parts, "", &mut removed);
    }
    removed
}

fn strip(table: &mut Table, parts: &[&str], prefix: &str, removed: &mut Vec<(String, Value)>) {
    let Some((head, rest)) = parts.split_first() else { return };
    let keys: Vec<String> = if *head == "*" {
        table.keys().cloned().collect()
    } else {
        table.contains_key(*head).then(|| (*head).to_owned()).into_iter().collect()
    };
    for key in keys {
        let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
        if rest.is_empty() {
            removed.extend(table.remove(&key).map(|value| (path, value)));
            continue;
        }
        match table.get_mut(&key) {
            Some(Value::Table(inner)) => strip(inner, rest, &path, removed),
            Some(Value::Array(items)) => strip_items(items, rest, &path, removed),
            _ => {}
        }
    }
}

/// An array met under a pattern: its `*` (the next part) stands for every element; each table element is filtered by
/// the parts after it.
fn strip_items(items: &mut [Value], parts: &[&str], prefix: &str, removed: &mut Vec<(String, Value)>) {
    let Some((head, rest)) = parts.split_first() else { return };
    if *head != "*" || rest.is_empty() {
        return;
    }
    for (i, item) in items.iter_mut().enumerate() {
        if let Value::Table(inner) = item {
            strip(inner, rest, &format!("{prefix}[{i}]"), removed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_keys_are_removed_and_reported() {
        let mut layer: Table = toml::from_str(
            r#"
            hooks = ["x"]
            name = "kept"
            [runners.a]
            executable = "/bin/a"
            models = { main = "m" }
            [runners.b]
            kind = "api"
            "#,
        )
        .unwrap();
        let removed = untrusted_keys(&mut layer, &["runners.*.executable", "hooks", "plugins.path"]);
        assert_eq!(removed, ["runners.a.executable", "hooks"]);
        assert!(layer["runners"]["a"].get("executable").is_none());
        assert_eq!(layer["runners"]["a"]["models"]["main"].as_str(), Some("m"));
        assert_eq!(layer["name"].as_str(), Some("kept"));
    }

    #[test]
    fn a_star_over_an_array_filters_every_table_in_it() {
        let mut layer: Table = toml::from_str(
            r#"
            [[sources]]
            id = "a"
            ast_grep = "/x/sg"
            [[sources]]
            id = "b"
            "#,
        )
        .unwrap();
        assert_eq!(untrusted_keys(&mut layer, &["sources.*.ast_grep"]), ["sources[0].ast_grep"]);
        let sources = layer["sources"].as_array().unwrap();
        assert!(sources[0].get("ast_grep").is_none());
        assert_eq!(sources[0]["id"].as_str(), Some("a"));
        assert_eq!(untrusted_keys(&mut layer, &["sources.ast_grep"]), Vec::<String>::new());
    }

    #[test]
    fn the_values_are_read_and_the_layer_stays() {
        let layer: Table =
            toml::from_str("[runners.a]\nexecutable = \"/bin/a\"\nargs = [\"-y\"]\nkind = \"cli\"\n").unwrap();
        let before = layer.clone();
        let gated = gated_values(&layer, &["runners.*.executable", "runners.*.args", "notify.command"]);
        let args = Value::Array(vec![Value::String("-y".into())]);
        assert_eq!(
            gated,
            [("runners.a.executable".to_owned(), Value::String("/bin/a".into())), ("runners.a.args".to_owned(), args)]
        );
        assert_eq!(layer, before);
    }

    #[test]
    fn nothing_matched_leaves_the_layer_alone() {
        let mut layer: Table = toml::from_str("a = 1").unwrap();
        assert_eq!(untrusted_keys(&mut layer, &["b.*", "a.c"]), Vec::<String>::new());
        assert_eq!(layer.len(), 1);
    }
}
