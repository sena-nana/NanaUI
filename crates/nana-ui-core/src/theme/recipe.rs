//! Component recipes: which semantic role a component family paints with.
//!
//! A recipe is the theme answering *"what does a Button look like"* instead of
//! the button answering it about itself. Issue #101 §1.4 F5 counted 448 role
//! decisions spread across component bodies and the extraction pass; this
//! module is where they move to.
//!
//! **Phase 1 scope.** Two tables land here, chosen because both already
//! resolve somewhere the installed theme is in hand:
//!
//! - [`ComponentRecipe`] — the default foreground of each component family,
//!   which `world/extraction.rs` used to decide in a 25-arm `match` over
//!   `StandardVisual`. It resolves per extract, so an installed recipe reaches
//!   live nodes with no reprojection.
//! - [`ButtonRecipe`] — the variant × state colour table `Button::project`
//!   used to carry inline. It resolves at **projection** time, so a recipe
//!   change reaches a button when that button is next projected, not when the
//!   theme is installed. That gap is the same shape as Issue #101 §1.4 F1 and
//!   is named by a test rather than left to be discovered; closing it is the
//!   Component Recipe phase (#100 §3), which moves the slots onto the node the
//!   way `RadiusTier` moved radius.
//!
//! Slots are authored as `Option` and **compile fail-closed**: a registry that
//! leaves a required slot unset is rejected, never silently defaulted. That is
//! the whole reason the authoring and compiled forms are different types.

use super::controls::{
    InputRecipe, InputRecipeDraft, MenuRecipe, MenuRecipeDraft, ProgressRecipe,
    ProgressRecipeDraft, RangeRecipe, RangeRecipeDraft, SegmentedRecipe, SegmentedRecipeDraft,
    SelectRecipe, SelectRecipeDraft, SwitchRecipe, SwitchRecipeDraft, TabsRecipe, TabsRecipeDraft,
    TreeViewRecipe, TreeViewRecipeDraft,
};
use super::dependency::ThemeDependencyMask;
use super::dialog::{DialogRecipe, DialogRecipeDraft};
use super::patch::RecipePatch;
use super::scrollbar::{ScrollbarRecipe, ScrollbarRecipeDraft};
use super::shape::{ShapeRecipe, ShapeRecipeDraft};
use super::toast::{ToastRecipe, ToastRecipeDraft};
use super::tokens::{TextWeight, TypeRole, TypographyTokens};
use crate::semantics::{ButtonKind, StatusTone};
use crate::style_model::SemanticColorRole;
use serde::{Deserialize, Serialize};

/// A named component recipe: every field present, what the runtime reads.
///
/// Declared with `recipe!`, which also writes its [`RecipeDraft`] and ties
/// both to one slot of the registry, so code that sets, patches or reads a
/// recipe is written once for all of them.
pub trait Recipe: Copy + PartialEq + 'static {
    type Draft: RecipeDraft<Recipe = Self> + From<Self>;

    /// The slot's name: its key in a theme file and the prefix of the field
    /// paths errors and diagnostics report.
    const SLOT: &'static str;
    /// What a change to this recipe dirties.
    const MASK: ThemeDependencyMask;

    fn registry_slot(registry: &mut ComponentThemeRegistry) -> &mut Self::Draft;
    fn patch_slot(patch: &mut RecipePatch) -> &mut Self::Draft;
    fn compiled(recipes: &CompiledRecipes) -> &Self;
}

/// Authoring form of a [`Recipe`]: the same fields, each stated or not.
pub trait RecipeDraft: Copy + Default + PartialEq + 'static {
    type Recipe: Recipe<Draft = Self>;

    /// Whether no field is stated.
    fn is_empty(&self) -> bool;
    /// `self` over `outer`: a field `self` states wins, the rest are `outer`'s.
    #[must_use]
    fn over(&self, outer: &Self) -> Self;
    /// Write the stated fields onto a complete recipe.
    fn apply(&self, recipe: &mut Self::Recipe);
    /// The recipe, or the path (`slot.field`, `slot.part.field`) of the
    /// first field not stated.
    fn complete(&self) -> Result<Self::Recipe, String>;
    /// The paths of the stated fields below the slot, in declaration order.
    fn stated(&self) -> Vec<String>;
}

/// Deserialize a draft field that is present in the input. A missing key is
/// "not stated" (`None`, from `serde(default)`); a key that is there is
/// stated whatever it holds, so `null` for an optional recipe field means
/// "stated as none", not "left alone".
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Whether a nested draft states nothing, so a file can leave it out.
pub(crate) fn states_nothing<T: Default + PartialEq>(draft: &T) -> bool {
    *draft == T::default()
}

/// A component family whose default foreground the theme decides.
///
/// A family is here because a paint path asks for its foreground by this id.
/// A component with a named recipe of its own (text inputs, selects, menus,
/// scrollbars) states its foreground there and has no entry: one component,
/// one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComponentRecipeId {
    /// Buttons and button-shaped chips.
    Button,
    /// Standalone icon glyphs.
    Icon,
    /// Checkbox and radio.
    Checkbox,
    /// Switch.
    Switch,
    /// Slider / range.
    Range,
    /// Cards and surfaces.
    Card,
    /// Modal frames and dialogs.
    Overlay,
    /// Accent-driven indicators: progress, spinner, badges, form-field chrome.
    Indicator,
}

impl ComponentRecipeId {
    /// Every family, in declaration order. The compiled registry is an array
    /// indexed by [`Self::index`], so this is also the storage order.
    pub const ALL: [Self; 8] = [
        Self::Button,
        Self::Icon,
        Self::Checkbox,
        Self::Switch,
        Self::Range,
        Self::Card,
        Self::Overlay,
        Self::Indicator,
    ];

    pub const COUNT: usize = Self::ALL.len();

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Button => "Button",
            Self::Icon => "Icon",
            Self::Checkbox => "Checkbox",
            Self::Switch => "Switch",
            Self::Range => "Range",
            Self::Card => "Card",
            Self::Overlay => "Overlay",
            Self::Indicator => "Indicator",
        }
    }
}

recipe_part! {
    /// One family's resolved foreground contract.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ComponentRecipe, draft ComponentRecipeDraft {
        optional {
            /// Foreground while the family's primary indicator is on (a checked box, a
            /// switch thrown on). `None` for families with no on/off indicator —
            /// asking for one is then a programming error, not a missing token.
            pub foreground_checked: SemanticColorRole,
        }
        /// Foreground at rest.
        pub foreground: SemanticColorRole,
    }
}

impl ComponentRecipeDraft {
    pub const fn plain(foreground: SemanticColorRole) -> Self {
        Self {
            foreground: Some(foreground),
            foreground_checked: None,
        }
    }

    pub const fn checkable(
        foreground: SemanticColorRole,
        foreground_checked: SemanticColorRole,
    ) -> Self {
        Self {
            foreground: Some(foreground),
            foreground_checked: Some(foreground_checked),
        }
    }
}

recipe_part! {
    /// One button variant's colour slots.
    ///
    /// `background` and `border` are `Option` because "no fill" and "no stroke"
    /// are real design answers for a ghost button — unlike [`Self::foreground`],
    /// which every variant must state.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ButtonVariantRecipe, draft ButtonVariantDraft {
        pub foreground: SemanticColorRole,
        pub background: Option<SemanticColorRole>,
        pub border: Option<SemanticColorRole>,
        pub hovered_background: SemanticColorRole,
        pub pressed_background: SemanticColorRole,
    }
}

/// Which button variant a slot belongs to. Mirrors [`ButtonKind`].
pub(super) const fn button_index(kind: ButtonKind) -> usize {
    match kind {
        ButtonKind::Ghost => 0,
        ButtonKind::Subtle => 1,
        ButtonKind::Selected => 2,
        ButtonKind::Primary => 3,
        ButtonKind::Warning => 4,
        ButtonKind::Danger => 5,
        ButtonKind::Text => 6,
        ButtonKind::Menu => 7,
    }
}

pub(super) const BUTTON_KINDS: [ButtonKind; 8] = [
    ButtonKind::Ghost,
    ButtonKind::Subtle,
    ButtonKind::Selected,
    ButtonKind::Primary,
    ButtonKind::Warning,
    ButtonKind::Danger,
    ButtonKind::Text,
    ButtonKind::Menu,
];

pub(super) const fn button_kind_name(kind: ButtonKind) -> &'static str {
    match kind {
        ButtonKind::Ghost => "Ghost",
        ButtonKind::Subtle => "Subtle",
        ButtonKind::Selected => "Selected",
        ButtonKind::Primary => "Primary",
        ButtonKind::Warning => "Warning",
        ButtonKind::Danger => "Danger",
        ButtonKind::Text => "Text",
        ButtonKind::Menu => "Menu",
    }
}

/// The compiled button table: one entry per [`ButtonKind`], plus the overlay
/// an invalid button paints on top of whichever variant it is.
///
/// `invalid_border` is an **overlay** state, not an exclusive one: an invalid
/// primary button keeps its primary fill and gains a danger stroke. Issue #100
/// §4 asks recipes to say which states are exclusive and which stack; this is
/// the first one that stacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ButtonRecipe {
    variants: [ButtonVariantRecipe; 8],
    pub invalid_border: SemanticColorRole,
}

impl ButtonRecipe {
    pub(super) const fn from_variants(
        variants: [ButtonVariantRecipe; 8],
        invalid_border: SemanticColorRole,
    ) -> Self {
        Self {
            variants,
            invalid_border,
        }
    }

    pub const fn variant(&self, kind: ButtonKind) -> ButtonVariantRecipe {
        self.variants[button_index(kind)]
    }
}

/// Authoring form of [`ButtonRecipe`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ButtonRecipeDraft {
    pub variants: [ButtonVariantDraft; 8],
    pub invalid_border: Option<SemanticColorRole>,
}

impl ButtonRecipeDraft {
    pub const EMPTY: Self = Self {
        variants: [ButtonVariantDraft::EMPTY; 8],
        invalid_border: None,
    };

    pub const fn empty() -> Self {
        Self::EMPTY
    }

    pub const fn all(recipe: ButtonRecipe) -> Self {
        Self {
            variants: [
                ButtonVariantDraft::all(recipe.variants[0]),
                ButtonVariantDraft::all(recipe.variants[1]),
                ButtonVariantDraft::all(recipe.variants[2]),
                ButtonVariantDraft::all(recipe.variants[3]),
                ButtonVariantDraft::all(recipe.variants[4]),
                ButtonVariantDraft::all(recipe.variants[5]),
                ButtonVariantDraft::all(recipe.variants[6]),
                ButtonVariantDraft::all(recipe.variants[7]),
            ],
            invalid_border: Some(recipe.invalid_border),
        }
    }

    pub const fn with(mut self, kind: ButtonKind, draft: ButtonVariantDraft) -> Self {
        self.variants[button_index(kind)] = draft;
        self
    }

    pub const fn variant(&self, kind: ButtonKind) -> ButtonVariantDraft {
        self.variants[button_index(kind)]
    }

    pub fn is_empty(&self) -> bool {
        self.invalid_border.is_none() && self.variants.iter().all(ButtonVariantDraft::is_empty)
    }

    #[must_use]
    pub fn over(&self, outer: &Self) -> Self {
        Self {
            variants: std::array::from_fn(|i| self.variants[i].over(&outer.variants[i])),
            invalid_border: self.invalid_border.or(outer.invalid_border),
        }
    }

    pub fn apply(&self, recipe: &mut ButtonRecipe) {
        for i in 0..8 {
            self.variants[i].apply(&mut recipe.variants[i]);
        }
        if let Some(invalid_border) = self.invalid_border {
            recipe.invalid_border = invalid_border;
        }
    }
}

recipe! {
    /// Which semantic role each status tone paints with.
    ///
    /// This replaces the free-standing `status_tone_role` helper in the runtime:
    /// "info is the accent colour" is a design-system decision, not a runtime one.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct StatusRecipe, draft StatusRecipeDraft, slot status(RECIPE_STATUS) {
        pub neutral: SemanticColorRole,
        pub info: SemanticColorRole,
        pub success: SemanticColorRole,
        pub warning: SemanticColorRole,
        pub danger: SemanticColorRole,
    }
}

impl StatusRecipe {
    /// The mapping both built-ins use. Light and dark disagree about what
    /// "warning" looks like, not about which role a warning paints with.
    pub const DEFAULT: Self = Self {
        neutral: SemanticColorRole::Muted,
        info: SemanticColorRole::Accent,
        success: SemanticColorRole::Success,
        warning: SemanticColorRole::Warning,
        danger: SemanticColorRole::Danger,
    };

    pub const fn role(self, tone: StatusTone) -> SemanticColorRole {
        match tone {
            StatusTone::Neutral => self.neutral,
            StatusTone::Info => self.info,
            StatusTone::Success => self.success,
            StatusTone::Warning => self.warning,
            StatusTone::Danger => self.danger,
        }
    }
}

/// One run of a component's own copy, as a recipe states it: CSS
/// `font-size` and `font-weight`. `weight: None` keeps the node's own.
///
/// Construct with [`Self::from_role`] (and optional [`Self::with_text_weight`]
/// or [`Self::with_weight`]) so theme compilation resolves `size` and `weight`
/// from the theme's [`TypographyTokens`] rather than duplicating pixel values.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeText {
    pub size: f32,
    pub weight: Option<u16>,
    /// Optional semantic typography role resolved against [`TypographyTokens`]
    /// at theme compilation time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TypeRole>,
    /// Optional semantic weight role resolved against [`TypographyTokens`] at
    /// theme compilation time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_weight: Option<TextWeight>,
}

impl RecipeText {
    pub const fn new(size: f32, weight: Option<u16>) -> Self {
        Self {
            size,
            weight,
            role: None,
            text_weight: None,
        }
    }

    /// Reference a [`TypeRole`] from the theme's [`TypographyTokens`].
    ///
    /// `size` starts at [`TypographyTokens::DEFAULT`] so uncompiled inspection
    /// still sees a valid value, and theme compilation resolves it against the
    /// theme's actual typography tokens.
    pub const fn from_role(role: TypeRole) -> Self {
        Self {
            size: TypographyTokens::DEFAULT.size(role),
            weight: None,
            role: Some(role),
            text_weight: None,
        }
    }

    /// Set a literal CSS font weight (1–1000), clearing any semantic
    /// [`TextWeight`] role.
    pub const fn with_weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self.text_weight = None;
        self
    }

    /// Reference a [`TextWeight`] from the theme's [`TypographyTokens`].
    pub const fn with_text_weight(mut self, weight: TextWeight) -> Self {
        self.weight = Some(TypographyTokens::DEFAULT.weight(weight));
        self.text_weight = Some(weight);
        self
    }

    /// Resolve any semantic [`Self::role`] / [`Self::text_weight`] against
    /// `typography`, leaving literal sizes and weights unchanged.
    pub const fn resolve(mut self, typography: TypographyTokens) -> Self {
        if let Some(role) = self.role {
            self.size = typography.size(role);
        }
        if let Some(weight) = self.text_weight {
            self.weight = Some(typography.weight(weight));
        }
        self
    }
}

macro_rules! registry_types {
    ($($slot:ident: $recipe:ident, $draft:ident;)*) => {
        /// Authoring form of the whole registry: the per-family foregrounds,
        /// the button table, and one draft per named recipe (see
        /// `for_each_recipe_slot!` for the list).
        #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
        pub struct ComponentThemeRegistry {
            pub families: [ComponentRecipeDraft; ComponentRecipeId::COUNT],
            pub button: ButtonRecipeDraft,
            $( #[serde(default)] pub $slot: $draft, )*
        }

        impl ComponentThemeRegistry {
            /// An empty registry. Compiling it fails on the first missing
            /// slot, which is the point: a theme that forgets a family is
            /// rejected, not patched.
            pub const fn empty() -> Self {
                Self {
                    families: [ComponentRecipeDraft::EMPTY; ComponentRecipeId::COUNT],
                    button: ButtonRecipeDraft::EMPTY,
                    $( $slot: $draft::EMPTY, )*
                }
            }
        }

        /// The validated registry the runtime reads. Every slot is present;
        /// lookups are array indexing by a typed enum or a field, never a
        /// string hash.
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct CompiledRecipes {
            families: [ComponentRecipe; ComponentRecipeId::COUNT],
            button: ButtonRecipe,
            $( pub(super) $slot: $recipe, )*
        }

        impl CompiledRecipes {
            /// Complete every named recipe of `registry`, or name the path
            /// of the first field a theme left unstated.
            pub(super) fn complete(
                families: [ComponentRecipe; ComponentRecipeId::COUNT],
                button: ButtonRecipe,
                registry: &ComponentThemeRegistry,
            ) -> Result<Self, String> {
                Ok(Self {
                    families,
                    button,
                    $(
                        $slot: RecipeDraft::complete(&registry.$slot)?,
                    )*
                })
            }

            /// The masks of the named recipes that differ between two
            /// registries.
            pub fn changed_mask(&self, other: &Self) -> ThemeDependencyMask {
                let mut mask = ThemeDependencyMask::NONE;
                $(
                    if self.$slot != other.$slot {
                        mask = mask.union(<$recipe as Recipe>::MASK);
                    }
                )*
                mask
            }

            $(
                #[doc = concat!("The compiled [`", stringify!($recipe), "`].")]
                pub const fn $slot(&self) -> &$recipe {
                    &self.$slot
                }
            )*
        }
    };
}

for_each_recipe_slot!(registry_types);

impl ComponentThemeRegistry {
    pub const fn with(mut self, id: ComponentRecipeId, draft: ComponentRecipeDraft) -> Self {
        self.families[id.index()] = draft;
        self
    }

    pub const fn draft(&self, id: ComponentRecipeId) -> ComponentRecipeDraft {
        self.families[id.index()]
    }
}

impl CompiledRecipes {
    /// The compiled recipe of type `R`: `recipes.get::<InputRecipe>()`.
    pub fn get<R: Recipe>(&self) -> &R {
        R::compiled(self)
    }

    pub const fn families_slice(&self) -> &[ComponentRecipe; ComponentRecipeId::COUNT] {
        &self.families
    }

    pub(crate) fn set_family(&mut self, id: ComponentRecipeId, recipe: ComponentRecipe) {
        self.families[id.index()] = recipe;
    }

    pub const fn family(&self, id: ComponentRecipeId) -> ComponentRecipe {
        self.families[id.index()]
    }

    /// Foreground for a family whose indicator is in the given state.
    ///
    /// `checked` on a family with no indicator falls back to the rest
    /// foreground rather than erroring: the caller asking is a paint path, and
    /// a paint path has to produce a colour.
    pub const fn foreground(&self, id: ComponentRecipeId, checked: bool) -> SemanticColorRole {
        let recipe = self.families[id.index()];
        match (checked, recipe.foreground_checked) {
            (true, Some(role)) => role,
            _ => recipe.foreground,
        }
    }

    pub const fn button(&self) -> &ButtonRecipe {
        &self.button
    }

    pub(crate) fn set_button(&mut self, button: ButtonRecipe) {
        self.button = button;
    }

    /// Re-resolve every role-backed [`RecipeText`] slot against `typography`.
    pub(crate) fn resolve_typography(&mut self, typography: TypographyTokens) {
        self.dialog.title = self.dialog.title.resolve(typography);
        self.toast.title = self.toast.title.resolve(typography);
        self.toast.description = self.toast.description.resolve(typography);
        self.toast.progress.percent = self.toast.progress.percent.resolve(typography);
    }
}
