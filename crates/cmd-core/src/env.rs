//! The environment block: variable names are case-insensitive but keep the case they were first
//! defined with, and listings come out sorted the way `SET` prints them.

use std::collections::BTreeMap;

/// A set of environment variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Environment {
    vars: BTreeMap<String, (String, String)>,
}

impl Environment {
    /// An empty environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds an environment from name/value pairs; later duplicates win.
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut env = Self::new();
        for (k, v) in pairs {
            env.set(&k.into(), &v.into());
        }
        env
    }

    /// The value of `name`, compared case-insensitively.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(&name.to_uppercase()).map(|(_, v)| v.as_str())
    }

    /// Defines `name`; an empty value removes it, as `SET name=` does.
    pub fn set(&mut self, name: &str, value: &str) {
        let key = name.to_uppercase();
        if value.is_empty() {
            self.vars.remove(&key);
            return;
        }
        match self.vars.get_mut(&key) {
            Some(entry) => entry.1 = value.to_string(),
            None => {
                self.vars.insert(key, (name.to_string(), value.to_string()));
            }
        }
    }

    /// Removes `name`; true when it existed.
    pub fn remove(&mut self, name: &str) -> bool {
        self.vars.remove(&name.to_uppercase()).is_some()
    }

    /// Every variable, sorted case-insensitively by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.vars.values().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The variables whose name starts with `prefix`, case-insensitively.
    pub fn with_prefix<'a>(&'a self, prefix: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
        let prefix = prefix.to_uppercase();
        self.vars.iter().filter(move |(key, _)| key.starts_with(&prefix)).map(|(_, (k, v))| (k.as_str(), v.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_case_insensitive_and_keep_their_first_spelling() {
        let mut env = Environment::new();
        env.set("Path", "a");
        env.set("PATH", "b");
        assert_eq!(env.get("path"), Some("b"));
        assert_eq!(env.iter().collect::<Vec<_>>(), vec![("Path", "b")]);
    }

    #[test]
    fn an_empty_value_removes_the_variable() {
        let mut env = Environment::from_pairs([("x", "1")]);
        env.set("X", "");
        assert_eq!(env.get("x"), None);
    }

    #[test]
    fn listing_is_sorted_case_insensitively() {
        let env = Environment::from_pairs([("b", "1"), ("A", "2"), ("c", "3")]);
        let names: Vec<_> = env.iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["A", "b", "c"]);
    }

    #[test]
    fn prefix_filter_matches_case_insensitively() {
        let env = Environment::from_pairs([("PROMPT", "1"), ("prog", "2"), ("x", "3")]);
        assert_eq!(env.with_prefix("pro").count(), 2);
    }
}
