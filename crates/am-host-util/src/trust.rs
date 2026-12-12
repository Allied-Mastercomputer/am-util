//! Keys a project may set only when the user trusts it: those that make the application start a program or load code.
//! An untrusted project's layer is filtered before it is merged, and the removed keys are reported.

use toml::{Table, Value};

/// Removes from `layer` every key matching one of `patterns` (dotted paths; `*` matches any one key) and returns the
/// removed keys' dotted paths, in pattern order and key order within a pattern.
pub fn untrusted_keys(layer: &mut Table, patterns: &[&str]) -> Vec<String> {
    let mut removed = Vec::new();
    for pattern in patterns {
        let parts: Vec<&str> = pattern.split('.').collect();
        strip(layer, &parts, "", &mut removed);
    }
    removed
}

fn strip(table: &mut Table, parts: &[&str], prefix: &str, removed: &mut Vec<String>) {
    let Some((head, rest)) = parts.split_first() else { return };
    let keys: Vec<String> = if *head == "*" {
        table.keys().cloned().collect()
    } else {
        table.contains_key(*head).then(|| (*head).to_owned()).into_iter().collect()
    };
    for key in keys {
        let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
        if rest.is_empty() {
            table.remove(&key);
            removed.push(path);
        } else if let Some(Value::Table(inner)) = table.get_mut(&key) {
            strip(inner, rest, &path, removed);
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
    fn nothing_matched_leaves_the_layer_alone() {
        let mut layer: Table = toml::from_str("a = 1").unwrap();
        assert_eq!(untrusted_keys(&mut layer, &["b.*", "a.c"]), Vec::<String>::new());
        assert_eq!(layer.len(), 1);
    }
}
