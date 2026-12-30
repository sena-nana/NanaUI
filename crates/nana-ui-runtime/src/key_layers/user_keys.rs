//! The user's own keys on top of a [`Keymap`]'s defaults, and who holds a key.

use nana_ui_core::{ActionId, ContextPredicate};

use super::{CapturedStroke, KeyBinding, Keymap};

/// Two actions of one layer that ask for the same keys in contexts that can
/// hold at once. The later one gets them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapConflict {
    pub sequence: Vec<CapturedStroke>,
    /// The action the keys go to.
    pub holder: ActionId,
    /// The action that asked for them too.
    pub other: ActionId,
}

/// What the user bound an action to, in place of its defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UserKeys {
    action: ActionId,
    sequences: Vec<Vec<CapturedStroke>>,
}

fn clashes(one: &KeyBinding, other: &KeyBinding) -> bool {
    one.sequence == other.sequence && one.when.can_overlap(&other.when)
}

impl Keymap {
    /// Give `action` the user's own keys: they replace its defaults, keep the
    /// `when` of its first default, and take the keys away from any other
    /// action that has them by default. An empty list leaves the action
    /// without keys. Keys the user gave two actions go to the one set last,
    /// so set saved ones in the order [`Self::all_user_keys`] gave them.
    ///
    /// Save them with [`format_key_sequence`](super::format_key_sequence);
    /// only what the user changed needs saving, since the defaults of every
    /// other action are worked out again. Returns `false` for a blank id.
    pub fn set_user_keys(
        &mut self,
        action: impl Into<ActionId>,
        sequences: impl IntoIterator<Item = Vec<CapturedStroke>>,
    ) -> bool {
        let Some(action) = action.into().normalized() else {
            return false;
        };
        self.user.retain(|keys| keys.action != action);
        self.user.push(UserKeys {
            action,
            sequences: sequences
                .into_iter()
                .filter(|sequence| !sequence.is_empty())
                .collect(),
        });
        self.settle();
        true
    }

    /// Put `action` back on its defaults, which also returns them where
    /// another action's keys no longer take them. Returns whether the user
    /// had changed it.
    pub fn clear_user_keys(&mut self, action: &ActionId) -> bool {
        let Some(action) = action.normalized() else {
            return false;
        };
        let before = self.user.len();
        self.user.retain(|keys| keys.action != action);
        let changed = self.user.len() != before;
        if changed {
            self.settle();
        }
        changed
    }

    /// Put every action back on its defaults.
    pub fn clear_all_user_keys(&mut self) {
        self.user.clear();
        self.settle();
    }

    /// The keys the user gave `action`; `None` while it keeps its defaults.
    pub fn user_keys(&self, action: &ActionId) -> Option<&[Vec<CapturedStroke>]> {
        let action = action.normalized()?;
        self.user
            .iter()
            .find(|keys| keys.action == action)
            .map(|keys| keys.sequences.as_slice())
    }

    /// Every action the user changed, with its keys, in the order they were
    /// set: what a settings file stores, as a list. The order decides which
    /// of two actions given the same keys has them, so a file that sorts by
    /// action would hand them over on the next start.
    pub fn all_user_keys(&self) -> impl Iterator<Item = (&ActionId, &[Vec<CapturedStroke>])> {
        self.user
            .iter()
            .map(|keys| (&keys.action, keys.sequences.as_slice()))
    }

    /// The bindings `action` has now, defaults and user keys settled.
    pub fn bindings_for(&self, action: &ActionId) -> impl Iterator<Item = &KeyBinding> {
        let action = action.normalized();
        self.bindings.iter().filter(move |binding| {
            !binding.sequence.is_empty()
                && action.is_some()
                && binding.action.normalized() == action
        })
    }

    /// The bindings of other actions that `sequence` would get in the way of
    /// if `action` took it: the same keys, or one the start of the other, in
    /// contexts that can hold at once. What a shortcut editor asks before it
    /// accepts a recorded stroke.
    pub fn holders_of(
        &self,
        sequence: &[CapturedStroke],
        action: &ActionId,
    ) -> impl Iterator<Item = &KeyBinding> {
        let action = action.normalized();
        let when = self.when_of(action.as_ref());
        self.bindings.iter().filter(move |binding| {
            !sequence.is_empty()
                && !binding.sequence.is_empty()
                && binding.action.normalized() != action
                && binding.when.can_overlap(&when)
                && (binding.sequence.starts_with(sequence)
                    || sequence.starts_with(&binding.sequence))
        })
    }

    /// Actions that ask for the same keys within the user's layer, or within
    /// the defaults of the actions the user left alone. A user key that takes
    /// another action's default is no conflict: that is what it is for.
    pub fn conflicts(&self) -> Vec<KeymapConflict> {
        let mut found = Vec::new();
        let mut layer = |bindings: &[KeyBinding]| {
            for (index, other) in bindings.iter().enumerate() {
                let holder = bindings[index + 1..].iter().rev().find(|later| {
                    later.action.normalized() != other.action.normalized() && clashes(later, other)
                });
                if let Some(holder) = holder
                    && !other.sequence.is_empty()
                {
                    found.push(KeymapConflict {
                        sequence: other.sequence.clone(),
                        holder: holder.action.clone(),
                        other: other.action.clone(),
                    });
                }
            }
        };
        layer(&self.user_bindings());
        layer(
            &self
                .untouched_defaults()
                .cloned()
                .collect::<Vec<KeyBinding>>(),
        );
        found
    }

    fn when_of(&self, action: Option<&ActionId>) -> ContextPredicate {
        self.defaults
            .iter()
            .find(|binding| action.is_some() && binding.action.normalized().as_ref() == action)
            .map(|binding| binding.when.clone())
            .unwrap_or_default()
    }

    fn untouched_defaults(&self) -> impl Iterator<Item = &KeyBinding> {
        self.defaults.iter().filter(|binding| {
            let action = binding.action.normalized();
            !self
                .user
                .iter()
                .any(|keys| Some(&keys.action) == action.as_ref())
        })
    }

    fn user_bindings(&self) -> Vec<KeyBinding> {
        self.user
            .iter()
            .flat_map(|keys| {
                let when = self.when_of(Some(&keys.action));
                keys.sequences.iter().map(move |sequence| {
                    KeyBinding::sequence(keys.action.clone(), sequence.iter().cloned())
                        .when(when.clone())
                })
            })
            .collect()
    }

    /// Work out the bindings in force. The last match wins, so the user's
    /// come after the defaults left standing.
    pub(super) fn settle(&mut self) {
        if self.user.is_empty() {
            self.bindings.clone_from(&self.defaults);
            return;
        }
        let user = self.user_bindings();
        let mut bindings: Vec<KeyBinding> = self
            .untouched_defaults()
            .filter(|binding| !user.iter().any(|taken| clashes(taken, binding)))
            .cloned()
            .collect();
        for (index, binding) in user.iter().enumerate() {
            let lost = user[index + 1..]
                .iter()
                .any(|later| later.action != binding.action && clashes(later, binding));
            if !lost {
                bindings.push(binding.clone());
            }
        }
        self.bindings = bindings;
    }
}

#[cfg(test)]
mod tests {
    use nana_ui_core::KeyContext;

    use super::super::{ActionDescriptor, ActionRegistry, KeymapMatch, KeymapState};
    use super::*;

    fn keys(text: &str) -> Vec<CapturedStroke> {
        super::super::parse_key_sequence(text).unwrap()
    }

    fn binding(action: &str, text: &str) -> KeyBinding {
        KeyBinding::sequence(action, keys(text))
    }

    fn keymap() -> (Keymap, ActionRegistry) {
        let mut registry = ActionRegistry::new();
        for id in ["save", "open", "find", "tool"] {
            registry.register(ActionDescriptor::new(id)).unwrap();
        }
        let keymap = Keymap::new([
            binding("save", "Ctrl+S"),
            binding("open", "Ctrl+O"),
            binding("find", "Ctrl+F"),
            binding("tool", "Ctrl+K Ctrl+T")
                .when(ContextPredicate::always().none_of(["text-input"])),
        ]);
        (keymap, registry)
    }

    fn hit(keymap: &Keymap, registry: &ActionRegistry, text: &str) -> KeymapMatch {
        let mut state = KeymapState::default();
        let mut last = KeymapMatch::NoMatch;
        for stroke in keys(text) {
            last = keymap.resolve(&mut state, stroke, &KeyContext::default(), registry);
        }
        last
    }

    fn label(keymap: &Keymap, action: &str) -> Vec<String> {
        keymap
            .bindings_for(&ActionId::new(action))
            .map(|binding| super::super::format_key_sequence(&binding.sequence))
            .collect()
    }

    #[test]
    fn a_users_key_replaces_the_default_and_leaves_no_key_with_two_actions() {
        let (mut keymap, registry) = keymap();
        let dispatch = |id: &str| KeymapMatch::Dispatch(ActionId::new(id));
        keymap.set_user_keys("save", [keys("Ctrl+O"), keys("F2")]);
        assert_eq!(hit(&keymap, &registry, "Ctrl+O"), dispatch("save"));
        assert_eq!(hit(&keymap, &registry, "F2"), dispatch("save"));
        assert_eq!(hit(&keymap, &registry, "Ctrl+S"), KeymapMatch::NoMatch);
        assert_eq!(label(&keymap, "save"), ["Ctrl+O", "F2"]);
        assert!(label(&keymap, "open").is_empty(), "its default is taken");

        keymap.set_user_keys("find", []);
        assert_eq!(hit(&keymap, &registry, "Ctrl+F"), KeymapMatch::NoMatch);
        assert_eq!(keymap.user_keys(&ActionId::new("find")), Some(&[][..]));

        // Putting one back returns the key to its default holder.
        assert!(keymap.clear_user_keys(&ActionId::new("save")));
        assert_eq!(hit(&keymap, &registry, "Ctrl+O"), dispatch("open"));
        assert_eq!(hit(&keymap, &registry, "Ctrl+S"), dispatch("save"));
        assert_eq!(keymap.all_user_keys().count(), 1);
        keymap.clear_all_user_keys();
        assert_eq!(hit(&keymap, &registry, "Ctrl+F"), dispatch("find"));
    }

    #[test]
    fn holders_and_conflicts_follow_the_contexts_the_actions_work_in() {
        let (mut keymap, _) = keymap();
        let holders = |keymap: &Keymap, text: &str, action: &str| -> Vec<String> {
            keymap
                .holders_of(&keys(text), &ActionId::new(action))
                .map(|binding| binding.action.as_str().to_owned())
                .collect()
        };
        assert_eq!(holders(&keymap, "Ctrl+O", "save"), ["open"]);
        assert!(holders(&keymap, "Ctrl+O", "open").is_empty());
        assert_eq!(
            holders(&keymap, "Ctrl+K", "save"),
            ["tool"],
            "a first stroke would never let the sequence finish"
        );
        keymap.push(
            binding("typing", "Ctrl+K Ctrl+T")
                .when(ContextPredicate::always().all_of(["text-input"])),
        );
        assert!(
            holders(&keymap, "Ctrl+K Ctrl+T", "typing").is_empty(),
            "the two never work at the same time"
        );
        assert!(keymap.conflicts().is_empty());

        keymap.set_user_keys("save", [keys("F2")]);
        keymap.set_user_keys("open", [keys("F2")]);
        assert_eq!(
            keymap.conflicts(),
            [KeymapConflict {
                sequence: keys("F2"),
                holder: ActionId::new("open"),
                other: ActionId::new("save"),
            }]
        );
        assert!(label(&keymap, "save").is_empty());
        assert_eq!(label(&keymap, "open"), ["F2"]);

        // Saved and read back in order, the same action has the key.
        let saved: Vec<_> = keymap
            .all_user_keys()
            .map(|(action, keys)| (action.clone(), keys.to_vec()))
            .collect();
        keymap.clear_all_user_keys();
        for (action, keys) in saved {
            keymap.set_user_keys(action, keys);
        }
        assert_eq!(label(&keymap, "open"), ["F2"]);
    }

    #[test]
    fn a_key_written_by_its_character_and_by_its_place_is_one_key() {
        for (default, user) in [("Shift+?", "Shift+/"), ("Ctrl+Shift+=", "Ctrl++")] {
            let mut keymap = Keymap::new([binding("help", default), binding("find", "Ctrl+F")]);
            assert_eq!(
                keymap
                    .holders_of(&keys(user), &ActionId::new("find"))
                    .count(),
                1,
                "{default} holds {user}"
            );
            keymap.set_user_keys("find", [keys(user)]);
            assert!(label(&keymap, "help").is_empty(), "{user} took {default}");
        }
    }
}
