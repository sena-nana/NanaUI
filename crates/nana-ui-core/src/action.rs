use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ActionId(String);

impl ActionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns a whitespace-trimmed copy, or `None` when the id is blank.
    pub fn normalized(&self) -> Option<Self> {
        let trimmed = self.0.trim();
        (!trimmed.is_empty()).then(|| Self(trimmed.to_owned()))
    }
}

impl fmt::Display for ActionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<&str> for ActionId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for ActionId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionPickerNavigation {
    Previous,
    Next,
    First,
    Last,
    Confirm,
    Dismiss,
}

impl ActionPickerNavigation {
    /// The move a key asks of an open picker: the vertical arrows, Home,
    /// End, Enter and Escape.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "ArrowUp" => Some(Self::Previous),
            "ArrowDown" => Some(Self::Next),
            "Home" => Some(Self::First),
            "End" => Some(Self::Last),
            "Enter" => Some(Self::Confirm),
            "Escape" => Some(Self::Dismiss),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPaletteItem {
    pub action: ActionId,
    pub label: String,
    pub category: Option<String>,
    pub shortcut: Option<String>,
}

impl CommandPaletteItem {
    pub fn new(action: impl Into<ActionId>, label: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            label: label.into(),
            category: None,
            shortcut: None,
        }
    }

    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandPaletteEvent {
    Search(String),
    Select(ActionId),
    Navigate(ActionPickerNavigation),
    Dismiss,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyContext {
    tags: BTreeSet<String>,
}

impl KeyContext {
    pub fn new(tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            tags: tags.into_iter().map(Into::into).collect(),
        }
    }

    pub fn contains(&self, tag: &str) -> bool {
        self.tags.contains(tag)
    }

    pub fn insert(&mut self, tag: impl Into<String>) -> bool {
        self.tags.insert(tag.into())
    }

    pub fn remove(&mut self, tag: &str) -> bool {
        self.tags.remove(tag)
    }

    pub fn with(mut self, tag: impl Into<String>) -> Self {
        self.insert(tag);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPredicate {
    all: BTreeSet<String>,
    any: BTreeSet<String>,
    none: BTreeSet<String>,
}

impl ContextPredicate {
    pub fn always() -> Self {
        Self::default()
    }

    pub fn all_of(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.all.extend(tags.into_iter().map(Into::into));
        self
    }

    pub fn any_of(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.any.extend(tags.into_iter().map(Into::into));
        self
    }

    pub fn none_of(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.none.extend(tags.into_iter().map(Into::into));
        self
    }

    pub fn matches(&self, context: &KeyContext) -> bool {
        self.all.iter().all(|tag| context.contains(tag))
            && (self.any.is_empty() || self.any.iter().any(|tag| context.contains(tag)))
            && self.none.iter().all(|tag| !context.contains(tag))
    }

    /// Whether some context matches both this and `other`: `false` only when
    /// one asks for a tag the other rules out.
    pub fn can_overlap(&self, other: &Self) -> bool {
        let shut_out = |one: &Self, two: &Self| {
            one.all.iter().any(|tag| two.none.contains(tag))
                || (!one.any.is_empty()
                    && one
                        .any
                        .iter()
                        .all(|tag| one.none.contains(tag) || two.none.contains(tag)))
        };
        !shut_out(self, other) && !shut_out(other, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_id_normalized_trims_whitespace_and_rejects_blank_ids() {
        assert_eq!(
            ActionId::new("  edit.undo \t\n").normalized(),
            Some(ActionId::new("edit.undo"))
        );
        assert_eq!(
            ActionId::new("file.save").normalized(),
            Some(ActionId::new("file.save"))
        );
        assert_eq!(ActionId::new("").normalized(), None);
        assert_eq!(ActionId::new("   \t\n  ").normalized(), None);
    }
}
