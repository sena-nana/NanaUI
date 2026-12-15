//! Native Mermaid diagrams in Markdown.
//!
//! A fence is parsed and laid out by `nana-ui-diagram` once per source,
//! measurement and size: both results sit in bounded process-wide caches,
//! so layout, measure and input passes over the same document reuse one
//! [`DiagramScene`]. The scene is theme-neutral; `crate::diagram_record::record`
//! turns it into a `PaintRecording` against the installed theme, which the scene
//! tessellates into vector meshes. A theme switch re-records without laying
//! the diagram out again.

use std::sync::{Arc, Mutex, OnceLock};

use nana_ui_diagram::{
    DiagramError, DiagramMetrics, DiagramScene, FixedMeasure, FontSpec, Limits, Parsed, TextMeasure,
};

#[cfg(test)]
use crate::diagram_record::record;

/// What a mermaid fence becomes.
#[derive(Debug, Clone)]
pub(crate) enum Outcome {
    /// A native drawing.
    Native(Arc<DiagramScene>),
    /// Source the engine cannot read: shown as a code block.
    Fallback,
}

/// The advance closure Markdown measures runs with, plus its identity.
pub(crate) struct Measurer<'a> {
    pub advances: Option<&'a crate::rich_text::MarkdownMeasure<'a>>,
    pub key: u64,
}

/// Body text size diagrams set their labels in, matching Markdown body text.
const FONT_SIZE: f32 = nana_ui_core::TypographyTokens::DEFAULT.body;

pub(crate) fn metrics() -> DiagramMetrics {
    DiagramMetrics::from_font_size(FONT_SIZE)
}

/// What a fence says about itself for assistive technology: its title,
/// description and element counts, from the cached parse.
pub(crate) fn describe(source: &str) -> Option<Description> {
    let parsed = parsed(source)?;
    let parsed = parsed.as_ref().as_ref().ok()?;
    Some(Description {
        title: parsed
            .meta
            .acc_title
            .clone()
            .or_else(|| parsed.meta.title.clone()),
        description: parsed.meta.acc_descr.clone(),
        summary: parsed.summary(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Description {
    pub title: Option<String>,
    pub description: Option<String>,
    pub summary: nana_ui_diagram::Summary,
}

fn parsed(source: &str) -> Option<Arc<Result<Parsed, DiagramError>>> {
    let limits = Limits::DEFAULT;
    if source.len() > limits.source_bytes {
        return None;
    }
    let hash = hash_str(source);
    let mut cache = parse_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(hit) = cache.get(source, hash, 0) {
        return Some(hit);
    }
    let parsed = Arc::new(nana_ui_diagram::parse(source, &limits));
    cache.insert(source, hash, 0, Arc::clone(&parsed));
    Some(parsed)
}

/// Lay out a fence's source, reusing earlier work for the same source and
/// measurement.
pub(crate) fn layout(source: &str, measurer: &Measurer<'_>) -> Outcome {
    let limits = Limits::DEFAULT;
    let Some(parsed) = parsed(source) else {
        return Outcome::Fallback;
    };
    let hash = hash_str(source);
    let parsed: &Parsed = match parsed.as_ref() {
        Ok(parsed) => parsed,
        Err(_) => return Outcome::Fallback,
    };
    let metrics = metrics();
    let key = measurer.key ^ metrics.key().rotate_left(17);
    {
        let mut cache = layout_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(hit) = cache.get(source, hash, key) {
            return hit;
        }
    }
    let adapter = Adapter(measurer);
    let outcome = match nana_ui_diagram::layout(parsed, &adapter, &metrics, &limits) {
        Ok(scene) => Outcome::Native(Arc::new(scene)),
        Err(_) => Outcome::Fallback,
    };
    layout_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(source, hash, key, outcome.clone());
    outcome
}

struct Adapter<'a, 'b>(&'a Measurer<'b>);

impl TextMeasure for Adapter<'_, '_> {
    fn key(&self) -> u64 {
        self.0.key
    }

    fn advances(&self, text: &str, font: FontSpec) -> Vec<f32> {
        if let Some(measure) = self.0.advances {
            let advances = measure(text, font.size, font.weight, font.italic, None);
            use unicode_segmentation::UnicodeSegmentation as _;
            if advances.len() == text.graphemes(true).count() {
                return advances;
            }
        }
        FixedMeasure.advances(text, font)
    }
}

/// A small least-recently-used map keyed by source text and a secondary key.
struct Lru<T> {
    entries: Vec<(Arc<str>, u64, u64, T, u64)>,
    clock: u64,
    cap: usize,
}

impl<T: Clone> Lru<T> {
    fn new(cap: usize) -> Self {
        Self {
            entries: Vec::new(),
            clock: 0,
            cap,
        }
    }

    fn get(&mut self, source: &str, hash: u64, key: u64) -> Option<T> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self
            .entries
            .iter_mut()
            .find(|(s, h, k, ..)| *h == hash && *k == key && s.as_ref() == source)?;
        entry.4 = clock;
        Some(entry.3.clone())
    }

    fn insert(&mut self, source: &str, hash: u64, key: u64, value: T) {
        self.clock += 1;
        if self.entries.len() >= self.cap
            && let Some(oldest) = (0..self.entries.len()).min_by_key(|&i| self.entries[i].4)
        {
            self.entries.swap_remove(oldest);
        }
        self.entries
            .push((Arc::from(source), hash, key, value, self.clock));
    }
}

fn parse_cache() -> &'static Mutex<Lru<Arc<Result<Parsed, DiagramError>>>> {
    static CACHE: OnceLock<Mutex<Lru<Arc<Result<Parsed, DiagramError>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Lru::new(256)))
}

fn layout_cache() -> &'static Mutex<Lru<Outcome>> {
    static CACHE: OnceLock<Mutex<Lru<Outcome>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Lru::new(128)))
}

fn hash_str(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in text.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed<'a>() -> Measurer<'a> {
        Measurer {
            advances: None,
            key: 0,
        }
    }

    #[test]
    fn layouts_are_reused_and_errors_pick_their_fallback() {
        let source = "flowchart LR\n  A[cached] --> B";
        let Outcome::Native(a) = layout(source, &fixed()) else {
            panic!("native")
        };
        let Outcome::Native(b) = layout(source, &fixed()) else {
            panic!("native")
        };
        assert!(Arc::ptr_eq(&a, &b));
        assert!(matches!(
            layout("flowchart LR\n  A --> B[unclosed", &fixed()),
            Outcome::Native(_) | Outcome::Fallback
        ));
        assert!(matches!(
            layout("notADiagram\n  x", &fixed()),
            Outcome::Fallback
        ));
        assert!(matches!(
            layout(
                "sequenceDiagram
  A->>B: hi",
                &fixed()
            ),
            Outcome::Native(_)
        ));
    }

    #[test]
    fn recording_resolves_roles_and_rerecords_per_theme() {
        let Outcome::Native(scene) = layout("flowchart TD\n  A[Start] -->|go| B{Check}", &fixed())
        else {
            panic!("native")
        };
        let light = record(
            &scene,
            nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Light),
            1.0,
        );
        let dark = record(
            &scene,
            nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Dark),
            1.0,
        );
        let half = record(
            &scene,
            nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Light),
            0.5,
        );
        assert_eq!(half.size, [scene.size[0] * 0.5, scene.size[1] * 0.5]);
        assert!(!light.recording.behind_children.is_empty());
        assert_ne!(*light.recording, *dark.recording);
        assert!(Arc::ptr_eq(&light.scene, &dark.scene));
        let texts = light
            .recording
            .behind_children
            .iter()
            .filter(|op| matches!(op, crate::custom_paint::PaintOp::Text { .. }))
            .count();
        assert_eq!(texts, 3);
    }
}
