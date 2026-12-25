//! Changes to a TOML text key by key, for a settings file a person also edits by hand: what a change does not name
//! stays as it was written, its comments and order included.

use toml_edit::{Array, DocumentMut, InlineTable, Item, Key, Table, Value};

/// One change to a TOML text.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyChange {
    /// The dotted key; a part with a dot of its own is quoted (`profiles."my.own".main`).
    pub key: String,
    /// The value to set, or none to take the key out.
    pub value: Option<toml::Value>,
}

impl KeyChange {
    /// Sets `key` to `value`.
    #[must_use]
    pub fn set(key: impl Into<String>, value: impl Into<toml::Value>) -> Self {
        Self { key: key.into(), value: Some(value.into()) }
    }

    /// Takes `key` out.
    #[must_use]
    pub fn unset(key: impl Into<String>) -> Self {
        Self { key: key.into(), value: None }
    }
}

/// Why a text was not changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EditError {
    /// The text is not TOML.
    #[error("the file is not valid TOML: {0}")]
    Parse(String),
    /// A key is not a dotted key.
    #[error("{0:?} is not a key")]
    Key(String),
    /// A part of a key holds something else than a table.
    #[error("{0} is not a table in this file")]
    NotTable(String),
    /// The key names a whole table of the text.
    #[error("{0} is a table in this file: change its keys one by one")]
    IsTable(String),
}

/// `text` with every one of `changes` made, in order. A value that was there keeps the comment after it. Taking out a key
/// takes the comment above it along, and the tables it leaves empty unless a comment stands above them; a key that is
/// not there is left at that.
///
/// # Errors
/// The text is not TOML, a key is not one, or a change would replace a table; nothing is changed then.
pub fn edit_keys(text: &str, changes: &[KeyChange]) -> Result<String, EditError> {
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| EditError::Parse(e.to_string()))?;
    for change in changes {
        let path = Key::parse(&change.key).map_err(|_| EditError::Key(change.key.clone()))?;
        let path: Vec<&str> = path.iter().map(Key::get).collect();
        match &change.value {
            Some(value) => set(doc.as_item_mut(), &path, value, &change.key)?,
            None => {
                unset(doc.as_item_mut(), &path, &change.key)?;
            }
        }
    }
    Ok(doc.to_string())
}

/// The value at the dotted `key` of `table`, by the same keys as [`KeyChange`]; none when there is none.
#[must_use]
pub fn key_value<'t>(table: &'t toml::Table, key: &str) -> Option<&'t toml::Value> {
    let path = Key::parse(key).ok()?;
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(table.get(first.get())?, |value, part| value.as_table()?.get(part.get()))
}

fn set(item: &mut Item, path: &[&str], value: &toml::Value, key: &str) -> Result<(), EditError> {
    let table = item.as_table_like_mut().ok_or_else(|| EditError::NotTable(key.to_owned()))?;
    let Some((name, rest)) = path.split_first() else { return Err(EditError::Key(key.to_owned())) };
    if !rest.is_empty() {
        let inner = table.entry(name).or_insert_with(|| {
            let mut new = Table::new();
            new.set_implicit(true);
            Item::Table(new)
        });
        return set(inner, rest, value, key);
    }
    let mut value = written(value);
    match table.get_mut(name) {
        Some(Item::Value(old)) if !old.is_inline_table() => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        None | Some(Item::None) => {
            table.insert(name, Item::Value(value));
        }
        Some(_) => return Err(EditError::IsTable(key.to_owned())),
    }
    Ok(())
}

/// Takes the key at `path` out of `item`; whether `item` is a table with nothing left to keep.
fn unset(item: &mut Item, path: &[&str], key: &str) -> Result<bool, EditError> {
    let Some((name, rest)) = path.split_first() else { return Err(EditError::Key(key.to_owned())) };
    let Some(table) = item.as_table_like_mut() else { return Ok(false) };
    let Some(inner) = table.get_mut(name) else { return Ok(false) };
    if rest.is_empty() {
        if inner.is_table_like() || inner.is_array_of_tables() {
            return Err(EditError::IsTable(key.to_owned()));
        }
        table.remove(name);
    } else if unset(inner, rest, key)? {
        table.remove(name);
    } else {
        return Ok(false);
    }
    let empty = table.is_empty();
    let noted = item.as_table().and_then(|t| t.decor().prefix()?.as_str()).is_some_and(|above| above.contains('#'));
    Ok(empty && !noted)
}

/// A value as the file writes it.
fn written(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(text) => text.as_str().into(),
        toml::Value::Integer(n) => (*n).into(),
        toml::Value::Float(n) => (*n).into(),
        toml::Value::Boolean(on) => (*on).into(),
        toml::Value::Datetime(at) => (*at).into(),
        toml::Value::Array(items) => Value::Array(items.iter().map(written).collect::<Array>()),
        toml::Value::Table(table) => {
            Value::InlineTable(table.iter().map(|(k, v)| (k.as_str(), written(v))).collect::<InlineTable>())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str =
        "# the house rules\nname = \"a\"\n\n# how dark\n[style]\nintensity = \"dark\" # for this arc\n\n\
                        [runner]\ntimeout = 5\nretry = { times = 2, wait = 30 }\n";

    fn edit(text: &str, changes: &[KeyChange]) -> String {
        edit_keys(text, changes).unwrap()
    }

    #[test]
    fn a_change_touches_only_its_own_line() {
        let changed =
            edit(FILE, &[KeyChange::set("style.intensity", "brutal"), KeyChange::set("runner.retry.times", 3)]);
        assert_eq!(changed, FILE.replace("\"dark\"", "\"brutal\"").replace("times = 2", "times = 3"));
        assert_eq!(edit(FILE, &[KeyChange::unset("runner.none"), KeyChange::unset("no.such.table")]), FILE);
    }

    #[test]
    fn a_new_key_opens_the_table_it_needs() {
        let list = toml::Value::try_from(["x", "y"]).unwrap();
        let changed = edit("", &[KeyChange::set("a.b.c", 1), KeyChange::set("a.b.d", list)]);
        assert_eq!(changed, "[a.b]\nc = 1\nd = [\"x\", \"y\"]\n");
        assert_eq!(edit("", &[KeyChange::set("roles.\"my.own\"", "main")]), "[roles]\n\"my.own\" = \"main\"\n");
    }

    #[test]
    fn a_table_left_empty_goes_unless_a_comment_stands_above_it() {
        let runner = [KeyChange::unset("runner.timeout"), KeyChange::unset("runner.retry.times")];
        assert!(edit(FILE, &runner).ends_with("[runner]\nretry = { wait = 30 }\n"));
        let all = [runner.as_slice(), &[KeyChange::unset("runner.retry.wait")]].concat();
        assert!(!edit(FILE, &all).contains("runner"));
        let changed = edit(FILE, &[KeyChange::unset("style.intensity")]);
        assert!(changed.contains("# how dark\n[style]\n"), "{changed}");
        assert!(!changed.contains("intensity"));
    }

    #[test]
    fn a_value_is_found_by_the_key_that_sets_it() {
        let table: toml::Table = edit(FILE, &[KeyChange::set("roles.\"my.own\"", "main")]).parse().unwrap();
        assert_eq!(key_value(&table, "runner.retry.wait"), Some(&toml::Value::Integer(30)));
        assert_eq!(key_value(&table, "roles.\"my.own\"").and_then(toml::Value::as_str), Some("main"));
        assert_eq!(
            (key_value(&table, "name.first"), key_value(&table, "none"), key_value(&table, "")),
            (None, None, None)
        );
    }

    #[test]
    fn what_cannot_be_done_is_refused() {
        let refused = |text, change| edit_keys(text, &[change]).unwrap_err();
        assert!(matches!(refused("a = ", KeyChange::unset("a")), EditError::Parse(_)));
        assert_eq!(refused(FILE, KeyChange::set("style", 1)), EditError::IsTable("style".into()));
        assert_eq!(refused(FILE, KeyChange::unset("runner.retry")), EditError::IsTable("runner.retry".into()));
        assert_eq!(refused(FILE, KeyChange::set("name.first", 1)), EditError::NotTable("name.first".into()));
        assert_eq!(refused(FILE, KeyChange::set("", 1)), EditError::Key(String::new()));
    }
}
