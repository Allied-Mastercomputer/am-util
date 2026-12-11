//! Layered configuration: TOML documents merged in order (a table merges key by key, any other value is replaced
//! whole), with the layer that set each value kept, so a merged value can say where it came from.

use std::collections::BTreeMap;

use toml::{Table, Value};

/// Configuration layers merged so far, and the layer that set each value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layers {
    merged: Table,
    origins: BTreeMap<String, String>,
}

/// One value of a configuration and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    /// Its dotted key (`embedder.url`, `sources[0].id`).
    pub key: String,
    /// The value as inline TOML.
    pub value: String,
    /// The layer that set it.
    pub origin: String,
}

impl Layers {
    /// No layer yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Merges `doc` over the layers before it; `layer` becomes the origin of every value `doc` sets.
    pub fn push(&mut self, layer: &str, doc: &Table) {
        merge(&mut self.merged, doc, layer, "", &mut self.origins);
    }

    /// The merged document.
    #[must_use]
    pub fn merged(&self) -> &Table {
        &self.merged
    }

    /// The layer that set a dotted key, or the one that set the nearest array or value holding it.
    #[must_use]
    pub fn origin(&self, key: &str) -> Option<&str> {
        let mut key = key;
        loop {
            if let Some(layer) = self.origins.get(key) {
                return Some(layer);
            }
            key = &key[..key.rfind(['.', '['])?];
        }
    }

    /// One line per value of `effective` (the typed result read back, defaults filled in), in key order: its key, its
    /// value, and the layer that set it, else `fallback` (the defaults).
    #[must_use]
    pub fn explain(&self, effective: &Table, fallback: &str) -> Vec<Explained> {
        let mut out = Vec::new();
        self.explain_table(effective, "", fallback, &mut out);
        out
    }

    /// Whether a layer wrote a dotted key (an element of an array of tables counts by its own keys).
    fn written(&self, key: &str) -> bool {
        let mut value: Option<&Value> = None;
        for part in key.split('.') {
            let (name, index) = match part.split_once('[') {
                Some((name, rest)) => (name, rest.trim_end_matches(']').parse::<usize>().ok()),
                None => (part, None),
            };
            let table = match value {
                None => Some(&self.merged),
                Some(v) => v.as_table(),
            };
            value = table.and_then(|t| t.get(name));
            if let Some(i) = index {
                value = value.and_then(Value::as_array).and_then(|items| items.get(i));
            }
            if value.is_none() {
                return false;
            }
        }
        true
    }

    fn explain_table(&self, table: &Table, prefix: &str, fallback: &str, out: &mut Vec<Explained>) {
        for (key, value) in table {
            self.explain_value(value, &join(prefix, key), fallback, out);
        }
    }

    fn explain_value(&self, value: &Value, key: &str, fallback: &str, out: &mut Vec<Explained>) {
        match value {
            Value::Table(table) => self.explain_table(table, key, fallback, out),
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_table) => {
                for (i, item) in items.iter().enumerate() {
                    self.explain_value(item, &format!("{key}[{i}]"), fallback, out);
                }
            }
            _ => {
                let origin = if self.written(key) { self.origin(key) } else { None };
                out.push(Explained {
                    key: key.to_owned(),
                    value: value.to_string(),
                    origin: origin.unwrap_or(fallback).to_owned(),
                });
            }
        }
    }
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

/// Deep merge of `over` into `base`, recording `layer` for each value set (a table is not a value of its own).
fn merge(base: &mut Table, over: &Table, layer: &str, prefix: &str, origins: &mut BTreeMap<String, String>) {
    for (key, value) in over {
        let path = join(prefix, key);
        match (value, base.get_mut(key)) {
            (Value::Table(over), Some(Value::Table(base))) => merge(base, over, layer, &path, origins),
            (Value::Table(over), _) => {
                let mut fresh = Table::new();
                merge(&mut fresh, over, layer, &path, origins);
                base.insert(key.clone(), Value::Table(fresh));
            }
            _ => {
                origins.retain(|k, _| !(k.starts_with(&path) && k[path.len()..].starts_with(['.', '['])));
                origins.insert(path, layer.to_owned());
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Table {
        text.parse().unwrap()
    }

    #[test]
    fn later_layers_win_key_by_key_and_keep_their_origin() {
        let mut layers = Layers::new();
        layers.push("user", &table("tools = [\"a\"]\n[server]\nurl = \"u\"\nbatch = 4\n"));
        layers.push("project", &table("root = \"kb\"\n[server]\nbatch = 8\n[[items]]\nid = \"x\"\n"));
        let merged = layers.merged();
        assert_eq!(merged["server"]["url"].as_str(), Some("u"));
        assert_eq!(merged["server"]["batch"].as_integer(), Some(8));
        assert_eq!((layers.origin("server.url"), layers.origin("server.batch")), (Some("user"), Some("project")));
        assert_eq!((layers.origin("items[0].id"), layers.origin("server")), (Some("project"), None));
        let effective = table(
            "root = \"kb\"\nlimit = 88\ntools = [\"a\"]\n[server]\nurl = \"u\"\nbatch = 8\n[[items]]\nid = \"x\"\nkeep = true\n",
        );
        let lines: Vec<String> = layers
            .explain(&effective, "default")
            .iter()
            .map(|e| format!("{} = {}  # {}", e.key, e.value, e.origin))
            .collect();
        assert_eq!(
            lines,
            [
                "items[0].id = \"x\"  # project",
                "items[0].keep = true  # default",
                "limit = 88  # default",
                "root = \"kb\"  # project",
                "server.batch = 8  # project",
                "server.url = \"u\"  # user",
                "tools = [\"a\"]  # user"
            ]
        );
    }

    #[test]
    fn a_replaced_value_forgets_the_origins_under_it() {
        let mut layers = Layers::new();
        layers.push("user", &table("[[items]]\nid = \"a\"\n"));
        layers.push("project", &table("items = []\n"));
        assert_eq!(layers.origin("items"), Some("project"));
        assert_eq!(layers.origins.len(), 1);
    }
}
