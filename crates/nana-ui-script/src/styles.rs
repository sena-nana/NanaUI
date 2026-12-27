//! Styles edited while the application runs.
//!
//! A `<style>` becomes a [`Sheet`] made here instead of by `build.rs`. Its
//! rules are data in the runtime's hot style table, so an edit of values
//! reaches mounted elements in place. The sheet itself holds what elements
//! are built with: class names, which rules react to `:hover` and the like,
//! and motion. When one of those changes there is a new sheet, and the views
//! are built again. Sheets live as long as the process.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

use nana_ui_core::LayoutStyle;
use nana_ui_runtime::ResponsiveAxis;
use nana_ui_runtime::view::__patch::AnimDirective;
use nana_ui_runtime::view::{
    __hot_register, Class, CompiledKeyframe, CompiledMotionValue, HotSheetAxis, HotStyleRule,
    HotStyleSheet, Implicit, KeyframeAnimation, Sheet, SheetAnimation, SheetQuery, SheetRule,
    SheetTransition, StylePatch, apply_hot_styles,
};
use nana_ui_view_codegen::{
    AnimationTrack, HotStylePatch, StopValue, StyleAt, StyleWarning, StylesheetData,
    declaration_patch, stylesheet_data,
};
use serde::Deserialize;

use crate::css::Css;
use nana_ui_script_engine::Value;

/// The part of `manifest.json` that is styles.
#[derive(Deserialize, Default)]
struct Manifest {
    components: BTreeMap<String, Source>,
    #[serde(default)]
    style: Computed,
}

/// What `:style` may be given: see `nana-ui-script-build`.
#[derive(Deserialize, Default, PartialEq, Eq)]
struct Computed {
    #[serde(default)]
    keys: BTreeSet<String>,
    #[serde(default)]
    words: BTreeSet<String>,
}

#[derive(Deserialize, Clone, PartialEq, Eq)]
struct Source {
    css: String,
    line: usize,
    classes: Vec<String>,
    inline: Vec<String>,
}

impl Source {
    fn same_styles(&self, other: &Self) -> bool {
        self.css == other.css && self.classes == other.classes && self.inline == other.inline
    }
}

/// The styles of one component.
#[derive(Clone)]
struct Styled {
    view: &'static str,
    shape: u64,
    rules: HotStyleSheet,
    classes: &'static [(&'static str, Class)],
    inline: &'static [(&'static str, Class)],
}

#[derive(Default)]
pub(crate) struct Styles {
    /// What was compiled last, by component.
    sources: BTreeMap<String, Source>,
    styled: HashMap<String, Styled>,
    computed: Computed,
    /// Declarations of `:style` compiled here, by name and value.
    declared: HashMap<(String, String), Option<HotStylePatch>>,
}

/// Styles that compiled and wait to be shown.
pub(crate) struct Change {
    next: Styles,
    /// Views whose rules have new values.
    pub apply: Vec<String>,
    /// Whether elements must be built again.
    pub rebuild: bool,
    pub warnings: Vec<String>,
}

fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}

fn located(id: &str, source: &Source, found: &StyleWarning) -> String {
    let start = match &found.at {
        StyleAt::Sheet(range) => range.start.min(source.css.len()),
        StyleAt::Template(_) => 0,
    };
    let before = source.css.get(..start).unwrap_or_default();
    let line = source.line + before.matches('\n').count();
    format!("{id}:{line}: {}", found.message)
}

impl Styles {
    /// `manifest` is the `manifest.json` the running views were built from.
    pub fn built(manifest: &str) -> Self {
        let manifest = serde_json::from_str::<Manifest>(manifest).unwrap_or_default();
        Self {
            sources: manifest.components,
            computed: manifest.style,
            ..Self::default()
        }
    }

    pub fn classes(&self, id: &str) -> Option<&'static [(&'static str, Class)]> {
        self.styled.get(id).map(|styled| styled.classes)
    }

    pub fn inline(&self, id: &str, text: &str) -> Option<Class> {
        let styled = self.styled.get(id)?;
        let found = styled.inline.iter().find(|(known, _)| *known == text);
        found.map(|(_, class)| *class)
    }

    /// Write a `:style` property that the build did not know, if a build of
    /// the running templates and scripts would.
    pub fn restyle(
        &mut self,
        name: &str,
        value: &Value,
        css: Css,
        layout: &mut LayoutStyle,
    ) -> bool {
        // A build has a word it finds in the sources, not one put together.
        let word = value.as_str().map(str::trim).filter(|_| css == Css::Other);
        if !self.computed.keys.contains(name)
            || word.is_some_and(|word| !self.computed.words.contains(word))
        {
            return false;
        }
        let text = match value {
            Value::Text(text) => text.trim().to_owned(),
            Value::Number(number) => number.to_string(),
            _ => return false,
        };
        // Computed values are many, and a view may live for days.
        if self.declared.len() > 4096 {
            self.declared.clear();
        }
        let known = self.declared.entry((name.to_owned(), text));
        let patch = known.or_insert_with_key(|(name, text)| {
            let made = declaration_patch(name, text);
            let in_px = |_| declaration_patch(name, &format!("{text}px"));
            match css {
                Css::Number(_) => made.or_else(in_px).ok(),
                _ => made.ok(),
            }
        });
        patch.as_ref().is_some_and(|patch| {
            patch.apply(layout);
            true
        })
    }

    /// Compile what changed. Nothing is shown before [`Self::commit`].
    pub fn change(&self, script: u32, manifest: &str) -> Result<Change, String> {
        let manifest: Manifest =
            serde_json::from_str(manifest).map_err(|e| format!("manifest.json: {e}"))?;
        let mut change = Change {
            next: Self {
                computed: manifest.style,
                ..Self::default()
            },
            apply: Vec::new(),
            rebuild: false,
            warnings: Vec::new(),
        };
        let mut errors = Vec::new();
        for (id, source) in manifest.components {
            let old = self.styled.get(&id);
            let same = self
                .sources
                .get(&id)
                .is_some_and(|known| known.same_styles(&source));
            if let Some(old) = old.filter(|_| same) {
                change.next.styled.insert(id.clone(), old.clone());
                change.next.sources.insert(id, source);
                continue;
            }
            let (data, inline) = compile(&source);
            errors.extend(data.errors.iter().map(|e| located(&id, &source, e)));
            if !same {
                let warnings = data.warnings.iter().map(|w| located(&id, &source, w));
                change.warnings.extend(warnings);
            }
            if !data.needs_build.is_empty() {
                // It keeps the styles it has, as `cargo build` made them.
                if !same {
                    change.warnings.push(format!(
                        "{id}: its styles use {}: run `cargo build` to see this edit",
                        data.needs_build.join(", ")
                    ));
                }
                if let Some(old) = old {
                    change.next.styled.insert(id.clone(), old.clone());
                }
                change.next.sources.insert(id, source);
                continue;
            }
            let shape = shape(&source, &data);
            let styled = match old {
                Some(old) if old.shape == shape => {
                    if old.rules != data.rules {
                        change.apply.push(id.clone());
                    }
                    Styled {
                        rules: data.rules,
                        ..old.clone()
                    }
                }
                _ => {
                    change.apply.push(id.clone());
                    change.rebuild = true;
                    let view = format!("script {script}: {id} {shape:x}");
                    sheet(view.leak(), shape, &source, data, inline)
                }
            };
            change.next.styled.insert(id.clone(), styled);
            change.next.sources.insert(id, source);
        }
        if errors.is_empty() {
            Ok(change)
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Show `change`: mounted elements follow at the next flush.
    pub fn commit(&mut self, change: Change) -> Result<(), String> {
        *self = change.next;
        for id in &change.apply {
            let styled = &self.styled[id];
            __hot_register(styled.view, styled.shape);
            apply_hot_styles(styled.view, styled.shape, styled.rules.clone())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// The class standing for the `style="…"` attribute numbered `at`: no
/// stylesheet can write one with a space.
fn inline_class(at: usize) -> String {
    format!("style {at}")
}

/// The component's `<style>`, then its `style` attributes as rules of their
/// own after it, so they win. The second part is their number.
fn compile(source: &Source) -> (StylesheetData, usize) {
    let mut data = stylesheet_data(&source.css);
    for (at, text) in source.inline.iter().enumerate() {
        let one = stylesheet_data(&format!(".x{{{text}}}"));
        let name = || vec![inline_class(at)];
        let rules = one.rules.rules.into_iter();
        data.rules.rules.extend(rules.map(|rule| HotStyleRule {
            classes: name(),
            ..rule
        }));
        data.transitions
            .extend(one.transitions.into_iter().map(|mut rule| {
                rule.classes = name();
                rule
            }));
        // An `animation` here names no `@keyframes`; the build says so too.
        let unlocated = |mut found: StyleWarning| {
            found.message = format!("style=\"{text}\": {}", found.message);
            found.at = StyleAt::Sheet(0..0);
            found
        };
        data.warnings
            .extend(one.warnings.into_iter().map(unlocated));
        data.errors.extend(one.errors.into_iter().map(unlocated));
    }
    (data, source.inline.len())
}

/// Everything elements are built with. Two sheets of one shape differ in
/// their rules' values only.
fn shape(source: &Source, data: &StylesheetData) -> u64 {
    let mut text = format!("{:?}{:?}", source.classes, source.inline);
    for rule in &data.rules.rules {
        let _ = write!(text, "{:?}{}{:?}", rule.classes, rule.pseudo, rule.query);
    }
    let _ = write!(text, "{:?}{:?}", data.transitions, data.animations);
    let mut hash = DefaultHasher::new();
    text.hash(&mut hash);
    hash.finish()
}

fn sheet(
    view: &'static str,
    shape: u64,
    source: &Source,
    data: StylesheetData,
    inline: usize,
) -> Styled {
    static NOTHING: StylePatch = StylePatch::new(|_| {});
    let mut names: Vec<String> = Vec::new();
    let mut numbers = |classes: &[String]| -> &'static [u16] {
        let number = |class: &String| {
            let at = names.iter().position(|known| known == class);
            at.unwrap_or_else(|| {
                names.push(class.clone());
                names.len() - 1
            }) as u16
        };
        leak(classes.iter().map(number).collect())
    };
    let rules = data.rules.rules.iter().map(|rule| SheetRule {
        classes: numbers(&rule.classes),
        pseudo: rule.pseudo,
        patch: &NOTHING,
        query: rule.query.as_ref().map(|query| {
            let name = query.name.clone().map(|name| &*name.leak());
            let axis = match query.axis {
                HotSheetAxis::Inline => ResponsiveAxis::Inline,
                HotSheetAxis::Block => ResponsiveAxis::Block,
                HotSheetAxis::Width => ResponsiveAxis::Width,
                HotSheetAxis::Height => ResponsiveAxis::Height,
            };
            let intervals = leak(query.intervals.clone());
            &*Box::leak(Box::new(SheetQuery::new(name, axis, intervals)))
        }),
    });
    let rules = leak(rules.collect());
    let transitions = data.transitions.iter().map(|rule| SheetTransition {
        classes: numbers(&rule.classes),
        pseudo: rule.pseudo,
        animate: leak(
            rule.items
                .iter()
                .map(|item| {
                    Implicit::new(item.property, millis(item.duration_ms))
                        .delay(millis(item.delay_ms))
                        .ease(item.easing)
                })
                .collect(),
        ),
    });
    let transitions = leak(transitions.collect());
    let mut animations = Vec::new();
    for rule in data.animations {
        animations.push(SheetAnimation {
            classes: numbers(&rule.classes),
            pseudo: rule.pseudo,
            animations: leak(rule.items.into_iter().map(directive).collect()),
        });
    }
    // A class whose rules are all empty still exists.
    numbers(&source.classes);
    let names: &'static [&'static str] =
        leak(names.into_iter().map(|name| &*name.leak()).collect());
    let made = Sheet::with_hot(rules, transitions, leak(animations), view, names);
    let made: &'static Sheet = Box::leak(Box::new(made));
    let class = |wanted: &str| {
        let at = names.iter().position(|name| *name == wanted)?;
        Some((names[at], Class::new(made, at as u16)))
    };
    let classes = source.classes.iter().filter_map(|name| class(name));
    let inline = (0..inline).filter_map(|at| {
        let text: &'static str = source.inline[at].clone().leak();
        Some((text, class(&inline_class(at))?.1))
    });
    Styled {
        view,
        shape,
        rules: data.rules,
        classes: leak(classes.collect()),
        inline: leak(inline.collect()),
    }
}

fn millis(ms: f32) -> Duration {
    Duration::from_nanos((f64::from(ms.max(0.0)) * 1_000_000.0).round() as u64)
}

fn directive(item: AnimDirective<AnimationTrack>) -> AnimDirective<KeyframeAnimation> {
    let track = match item {
        AnimDirective::PlayState(state) => return AnimDirective::PlayState(state),
        AnimDirective::Clear => return AnimDirective::Clear,
        AnimDirective::Track(track) => track,
    };
    let stops = track.stops.into_iter();
    let stops = stops.map(|(offset, value, easing)| CompiledKeyframe {
        offset,
        value: match value {
            StopValue::Scalar(value) => CompiledMotionValue::Scalar(value),
            StopValue::Transform(value) => CompiledMotionValue::Transform(value),
        },
        easing,
    });
    AnimDirective::Track(KeyframeAnimation {
        name: track.name.leak(),
        property: track.property,
        keyframes: leak(stops.collect()),
        duration_ms: track.duration_ms,
        delay_ms: track.delay_ms,
        curve: track.curve,
        iterations: track.iterations,
        direction: track.direction,
        fill_mode: track.fill_mode,
        play_state: track.play_state,
    })
}
