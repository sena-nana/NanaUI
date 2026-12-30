//! What waits until the view shows what JS changed: `nextTick`, `onUpdated`
//! and what is asked of a control through its template ref.

use std::rc::Rc;

use nana_ui_runtime::view::{NodeRef, on_cleanup};
use nana_ui_runtime::{AppContext, Entity, FrameworkError, ScrollOffset, ScrollView, StableNodeId};

use crate::script::{Inner, Level, ScriptId};
use nana_ui_script_engine::Entry;
use nana_ui_script_engine::Value;

/// `COMMAND` and `TICK` of `js/outbox.js`, in the order they were asked.
pub(crate) enum Due {
    Tick,
    /// The block, its template ref, and the name with what follows it.
    Command(u32, u32, Value),
}

impl Inner {
    /// Have `due` done when this script's view has applied its changes. One
    /// asked for before the view is mounted waits for it.
    pub(crate) fn later(&self, due: Due) {
        let mut waiting = self.due.borrow_mut();
        waiting.push(due);
        if waiting.len() == 1 {
            self.wait();
        }
    }

    fn wait(&self) {
        let script = self.id();
        if let Some(after) = self.after.get() {
            after.run(move |cx| {
                if let Some(inner) = script.get() {
                    inner.run_due(cx);
                }
            });
        }
    }

    /// The view of `script` is in `cx` from now on.
    pub(crate) fn shown_in(self: Rc<Self>, cx: &AppContext) {
        self.after.set(Some(cx.after_flush()));
        if !self.due.borrow().is_empty() {
            self.wait();
        }
    }

    fn run_due(&self, cx: &mut AppContext) {
        for due in self.due.take() {
            match due {
                Due::Tick => _ = self.call(Entry::Ticked, &[]),
                Due::Command(block, at, asked) => {
                    let node = self.nodes.borrow().get(&(block, at)).copied();
                    // Gone: a branch closed, as an element of a browser's
                    // page that was removed.
                    let Some(node) = node.and_then(|node| node.get_untracked()) else {
                        continue;
                    };
                    let [Value::Text(name), rest @ ..] = asked.items() else {
                        continue;
                    };
                    match command(cx, node, name, rest) {
                        Ok(true) => {}
                        Ok(false) => {
                            let what = format!("{name}(): the element has no such thing");
                            self.say(Level::Error, &what);
                        }
                        Err(error) => self.say(Level::Error, &format!("{name}(): {error}")),
                    }
                }
            }
        }
    }

    /// Let commands find `node` as `at` of `block`, while the element is
    /// shown.
    pub(crate) fn name_node(script: ScriptId, block: u32, at: u32, node: NodeRef) {
        let named = move |write: fn(&Self, (u32, u32), NodeRef)| {
            if let Some(inner) = script.get() {
                write(&inner, (block, at), node);
            }
        };
        named(|inner, key, node| _ = inner.nodes.borrow_mut().insert(key, node));
        on_cleanup(move || {
            named(|inner, key, node| {
                let mut nodes = inner.nodes.borrow_mut();
                // Not the one that took its place.
                if nodes.get(&key) == Some(&node) {
                    nodes.remove(&key);
                }
            });
        });
    }
}

/// `false`: `node` is nothing that can do it.
fn command(
    cx: &mut AppContext,
    node: StableNodeId,
    name: &str,
    given: &[Value],
) -> Result<bool, FrameworkError> {
    let Some(document) = cx.world().document_of(node) else {
        return Ok(true);
    };
    match name {
        // What takes no focus stays without, as in a browser.
        "focus" => _ = cx.focus_node(document, node)?,
        "blur" => {
            if cx.world().focused(document) == Some(node) {
                cx.clear_focus(document)?;
            }
        }
        "select" => {
            cx.focus_node(document, node)?;
            if cx.world().focused(document) == Some(node) {
                cx.select_all_focused_text(document)?;
            }
        }
        "scrollIntoView" => cx.reveal_node(node, 0.0)?,
        "scrollTo" => {
            let view = Entity::<ScrollView>::from_stable_id(node);
            if cx.read(view, |_| ()).is_err() {
                return Ok(false);
            }
            let now = cx.world().scroll_offset(node).unwrap_or_default();
            // `scrollTo(x, y)` or `scrollTo({ left, top })`.
            let (x, y) = match given {
                [place @ Value::Object(_), ..] => (place.get("left"), place.get("top")),
                [x, y, ..] => (x, y),
                _ => return Ok(true),
            };
            let to = |value: &Value, now: f32| value.as_f64().map_or(now, |value| value as f32);
            let offset = ScrollOffset {
                x: to(x, now.x),
                y: to(y, now.y),
            };
            cx.scroll_to(view, offset)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
