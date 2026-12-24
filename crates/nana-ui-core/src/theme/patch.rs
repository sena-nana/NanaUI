//! Typed sparse theme patches shared by `ThemeScope` (#104) and `ThemePackage` (#109).

use serde::{Deserialize, Serialize};

use super::controls::{
    InputRecipe, InputRecipeDraft, MenuRecipe, MenuRecipeDraft, ProgressRecipe,
    ProgressRecipeDraft, RangeRecipe, RangeRecipeDraft, SegmentedRecipe, SegmentedRecipeDraft,
    SelectRecipe, SelectRecipeDraft, SwitchRecipe, SwitchRecipeDraft, TabsRecipe, TabsRecipeDraft,
    TreeViewRecipe, TreeViewRecipeDraft,
};
use super::definition::validate_compiled_theme;
use super::dependency::ThemeDependencyMask;
use super::recipe::{
    ButtonRecipe, ButtonVariantDraft, ButtonVariantRecipe, CompiledRecipes, ComponentRecipe,
    ComponentRecipeDraft, ComponentRecipeId, ComponentThemeRegistry, Recipe, RecipeDraft,
    StatusRecipe, StatusRecipeDraft, button_index,
};
use super::{
    AccentRamp, BorderTokens, CompiledTheme, CornerShape, DialogRecipe, EffectTokens,
    FocusRingMetrics, KeycapMetrics, MotionTokens, OpacityTokens, ScrollbarRecipe, ShadowToken,
    ShapeRecipe, SpacingTokens, SurfaceSpec, SurfaceTokens, SwitchMetrics, ThemeAppearance,
    ThemeCompileError, ThemeDefinition, ThemeMetrics, ToastRecipe, TreeMetrics, TypographyTokens,
};
use super::{DialogRecipeDraft, ScrollbarRecipeDraft, ShapeRecipeDraft, ToastRecipeDraft};
use crate::ScrollbarMetrics;
use crate::motion::Easing;
use crate::semantics::ButtonKind;
use crate::style_model::{ColorOverrides, SemanticColor, SemanticColorRole};

token_patch! {
    /// Sparse patch over [`ThemeMetrics`].
    pub struct ThemeMetricsPatch for ThemeMetrics {
        pub radius_xs: f32 => METRICS,
        pub radius_sm: f32 => METRICS,
        pub radius_md: f32 => METRICS,
        pub radius_lg: f32 => METRICS,
        pub radius_xl: f32 => METRICS,
        pub radius_xxl: f32 => METRICS,
        pub compact_control_height: f32 => METRICS,
        pub control_height: f32 => METRICS,
        pub compact_control_padding_x: f32 => METRICS,
        pub control_padding_x: f32 => METRICS,
        pub selection_height: f32 => METRICS,
        pub icon_button_size: f32 => METRICS,
        pub panel_padding_x: f32 => METRICS,
        pub panel_padding_y: f32 => METRICS,
        pub field_padding_x: f32 => METRICS,
        pub list_item_padding_x: f32 => METRICS,
        pub large_control_padding_x: f32 => METRICS,
        pub scrollbar: ScrollbarMetrics => RECIPE_SCROLLBAR,
        pub switch: SwitchMetrics => METRICS,
        pub tree: TreeMetrics => METRICS,
        pub keycap: KeycapMetrics => METRICS,
        pub corner_shape: CornerShape => EFFECT,
        pub focus_ring: FocusRingMetrics => EFFECT,
    }
}

impl ThemeMetricsPatch {
    pub fn from_metrics(m: ThemeMetrics) -> Self {
        Self::from_tokens(m)
    }
}

token_patch! {
    /// Sparse patch over [`SpacingTokens`].
    pub struct SpacingPatch for SpacingTokens {
        pub xxs: f32 => METRICS,
        pub xs: f32 => METRICS,
        pub sm: f32 => METRICS,
        pub md: f32 => METRICS,
        pub lg: f32 => METRICS,
        pub xl: f32 => METRICS,
        pub xxl: f32 => METRICS,
        pub xxxl: f32 => METRICS,
        pub page_tight: f32 => METRICS,
        pub page: f32 => METRICS,
    }
}

token_patch! {
    /// Sparse patch over [`BorderTokens`].
    pub struct BorderPatch for BorderTokens {
        pub hairline: f32 => METRICS,
    }
}

token_patch! {
    /// Sparse patch over [`OpacityTokens`].
    pub struct OpacityPatch for OpacityTokens {
        pub warning_soft: f32 => PALETTE,
        pub warning_soft_hover: f32 => PALETTE,
        pub warning_soft_pressed: f32 => PALETTE,
        pub danger_soft_hover: f32 => PALETTE,
        pub danger_soft_pressed: f32 => PALETTE,
        pub secondary_text: f32 => EFFECT,
        pub disabled: f32 => EFFECT,
        pub notice_tint: f32 => EFFECT,
    }
}

token_patch! {
    /// Sparse patch over [`TypographyTokens`].
    pub struct TypographyPatch for TypographyTokens {
        pub hint: f32 => TYPOGRAPHY_LAYOUT,
        pub meta: f32 => TYPOGRAPHY_LAYOUT,
        pub body: f32 => TYPOGRAPHY_LAYOUT,
        pub section: f32 => TYPOGRAPHY_LAYOUT,
        pub card_title: f32 => TYPOGRAPHY_LAYOUT,
        pub heading: f32 => TYPOGRAPHY_LAYOUT,
        pub title: f32 => TYPOGRAPHY_LAYOUT,
        pub display: f32 => TYPOGRAPHY_LAYOUT,
        pub line: f32 => TYPOGRAPHY_LAYOUT,
        pub line_tall: f32 => TYPOGRAPHY_LAYOUT,
        pub regular: u16 => TYPOGRAPHY_SHAPE,
        pub medium: u16 => TYPOGRAPHY_SHAPE,
        pub semibold: u16 => TYPOGRAPHY_SHAPE,
        pub bold: u16 => TYPOGRAPHY_SHAPE,
    }
}

token_patch! {
    /// Sparse patch over [`MotionTokens`].
    pub struct MotionPatch for MotionTokens {
        pub hover_color_ms: u16 => MOTION_POLICY,
        pub overlay_fade_ms: u16 => MOTION_POLICY,
        pub menu_opacity_ms: u16 => MOTION_POLICY,
        pub menu_pop_ms: u16 => MOTION_POLICY,
        pub sidebar_collapse_ms: u16 => MOTION_POLICY,
        pub skeleton_pulse_ms: u16 => MOTION_POLICY,
        pub spinner_rotation_ms: u16 => MOTION_POLICY,
        pub loading_spin_ms: u16 => MOTION_POLICY,
        pub attention_ms: u16 => MOTION_POLICY,
        pub attention_hold: f32 => MOTION_POLICY,
        pub linear_easing: Easing => MOTION_POLICY,
        pub standard_easing: Easing => MOTION_POLICY,
        pub expand_easing: Easing => MOTION_POLICY,
        pub emphasized_easing: Easing => MOTION_POLICY,
    }
}

token_patch! {
    /// Sparse patch over [`EffectTokens`].
    pub struct EffectPatch for EffectTokens {
        pub surface: ShadowToken => EFFECT,
        pub overlay: ShadowToken => EFFECT,
        pub menu: ShadowToken => EFFECT,
        pub dropdown: ShadowToken => EFFECT,
        pub menu_bar: ShadowToken => EFFECT,
        pub media_scrim: SemanticColor => EFFECT,
        pub media_foreground: SemanticColor => EFFECT | PALETTE,
        pub media_hover_alpha: f32 => EFFECT,
        pub media_pressed_alpha: f32 => EFFECT,
        pub media_danger_pressed_alpha: f32 => EFFECT,
        pub modal_scrim: SemanticColor => EFFECT,
        pub modal_scrim_blur: f32 => EFFECT,
    }
}

token_patch! {
    /// Sparse patch over [`SurfaceTokens`].
    #[derive(Eq)]
    pub struct SurfacePatch for SurfaceTokens {
        pub window: SurfaceSpec => EFFECT,
        pub chrome: SurfaceSpec => EFFECT,
    }
}

/// Sparse patch over [`ButtonRecipe`]: overrides individual [`ButtonKind`] variants
/// and/or `invalid_border`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ButtonRecipePatch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<(ButtonKind, ButtonVariantRecipe)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid_border: Option<SemanticColorRole>,
}

impl ButtonRecipePatch {
    pub fn is_empty(&self) -> bool {
        self.variants.is_empty() && self.invalid_border.is_none()
    }

    #[must_use]
    pub fn with_variant(mut self, kind: ButtonKind, variant: ButtonVariantRecipe) -> Self {
        match self.variants.iter_mut().find(|(k, _)| *k == kind) {
            Some(entry) => entry.1 = variant,
            None => self.variants.push((kind, variant)),
        }
        self
    }

    #[must_use]
    pub fn over(&self, outer: &Self) -> Self {
        let mut merged = outer.clone();
        for &(kind, variant) in &self.variants {
            merged = merged.with_variant(kind, variant);
        }
        if let Some(invalid_border) = self.invalid_border {
            merged.invalid_border = Some(invalid_border);
        }
        merged
    }

    pub fn apply_to_compiled(&self, base: &ButtonRecipe) -> ButtonRecipe {
        let mut variants = [
            base.variant(ButtonKind::Ghost),
            base.variant(ButtonKind::Subtle),
            base.variant(ButtonKind::Selected),
            base.variant(ButtonKind::Primary),
            base.variant(ButtonKind::Warning),
            base.variant(ButtonKind::Danger),
            base.variant(ButtonKind::Text),
            base.variant(ButtonKind::Menu),
        ];
        for &(kind, variant) in &self.variants {
            variants[button_index(kind)] = variant;
        }
        ButtonRecipe::from_variants(variants, self.invalid_border.unwrap_or(base.invalid_border))
    }

    pub fn apply_to_definition(&self, target: &mut super::ButtonRecipeDraft) {
        for &(kind, variant) in &self.variants {
            target.variants[button_index(kind)] = ButtonVariantDraft::all(variant);
        }
        if let Some(invalid_border) = self.invalid_border {
            target.invalid_border = Some(invalid_border);
        }
    }
}

macro_rules! recipe_patch {
    ($($slot:ident: $recipe:ident, $draft:ident;)*) => {
        /// Sparse patch over component recipes: family foregrounds, button
        /// variants, and for each named recipe the fields it changes.
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct RecipePatch {
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub families: Vec<(ComponentRecipeId, ComponentRecipe)>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub button: Option<ButtonRecipePatch>,
            $(
                #[serde(default, skip_serializing_if = "RecipeDraft::is_empty")]
                pub $slot: $draft,
            )*
        }

        impl RecipePatch {
            fn named_is_empty(&self) -> bool {
                true $( && RecipeDraft::is_empty(&self.$slot) )*
            }

            fn named_over(&self, merged: &mut Self) {
                $( merged.$slot = RecipeDraft::over(&self.$slot, &merged.$slot); )*
            }

            fn named_mask(&self) -> ThemeDependencyMask {
                let mut mask = ThemeDependencyMask::NONE;
                $(
                    if !RecipeDraft::is_empty(&self.$slot) {
                        mask = mask.union(<$recipe as Recipe>::MASK);
                    }
                )*
                mask
            }

            fn apply_named_to_definition(&self, registry: &mut ComponentThemeRegistry) {
                $( registry.$slot = RecipeDraft::over(&self.$slot, &registry.$slot); )*
            }

            fn apply_named_to_compiled(&self, recipes: &mut CompiledRecipes) {
                $( RecipeDraft::apply(&self.$slot, &mut recipes.$slot); )*
            }

            fn describe_named(&self, out: &mut Vec<(String, String)>) {
                $(
                    for field in RecipeDraft::stated(&self.$slot) {
                        out.push((
                            format!("recipes.{}.{field}", <$recipe as Recipe>::SLOT),
                            "overridden".into(),
                        ));
                    }
                )*
            }
        }
    };
}

for_each_recipe_slot!(recipe_patch);

impl RecipePatch {
    pub fn is_empty(&self) -> bool {
        self.families.is_empty()
            && self.button.as_ref().is_none_or(ButtonRecipePatch::is_empty)
            && self.named_is_empty()
    }

    /// Replace the whole of one named recipe.
    #[must_use]
    pub fn with_recipe<R: Recipe>(self, recipe: R) -> Self {
        self.with_recipe_fields(R::Draft::from(recipe))
    }

    /// State some fields of one named recipe, keeping what this patch already
    /// states about its others.
    #[must_use]
    pub fn with_recipe_fields<D: RecipeDraft>(mut self, fields: D) -> Self {
        let slot = D::Recipe::patch_slot(&mut self);
        *slot = fields.over(slot);
        self
    }

    #[must_use]
    pub fn with_family(mut self, id: ComponentRecipeId, recipe: ComponentRecipe) -> Self {
        match self.families.iter_mut().find(|(k, _)| *k == id) {
            Some(entry) => entry.1 = recipe,
            None => self.families.push((id, recipe)),
        }
        self
    }

    #[must_use]
    pub fn over(&self, outer: &Self) -> Self {
        let mut merged = outer.clone();
        for &(id, recipe) in &self.families {
            merged = merged.with_family(id, recipe);
        }
        merged.button = match (&self.button, &outer.button) {
            (Some(inner), Some(out)) => Some(inner.over(out)),
            (Some(inner), None) => Some(inner.clone()),
            (None, Some(out)) => Some(out.clone()),
            (None, None) => None,
        };
        self.named_over(&mut merged);
        merged
    }

    pub fn affected_mask(&self) -> ThemeDependencyMask {
        let mut mask = ThemeDependencyMask::NONE;
        if !self.families.is_empty() {
            mask = mask.union(ThemeDependencyMask::RECIPE_FAMILY);
        }
        if self.button.as_ref().is_some_and(|b| !b.is_empty()) {
            mask = mask.union(ThemeDependencyMask::RECIPE_BUTTON);
        }
        mask = mask.union(self.named_mask());
        mask
    }
}

fn merge_patch_opt<T: Clone>(
    inner: Option<&T>,
    outer: Option<&T>,
    combine: impl FnOnce(&T, &T) -> T,
) -> Option<T> {
    match (inner, outer) {
        (Some(i), Some(o)) => Some(combine(i, o)),
        (Some(i), None) => Some(i.clone()),
        (None, Some(o)) => Some(o.clone()),
        (None, None) => None,
    }
}

macro_rules! theme_patch_sections {
    (
        $(
            $field:ident : $patch_ty:ident => {
                def: $def_path:ident $(.$def_sub:ident)*,
                comp: $comp_path:ident $(.$comp_sub:ident)*,
                desc: $desc:literal,
                patch_fn: $patch_fn:ident,
                $(whole_fn: $whole_fn:ident : $tok_ty:ident,)?
            }
        )*
    ) => {
        /// Unified typed delta over a theme, consumed by both subtree `ThemeScope`
        /// (#104) and file/wire `ThemePackage` (#109).
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct ThemePatch {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub appearance: Option<ThemeAppearance>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub accent: Option<AccentRamp>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub colors: Option<ColorOverrides>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub titlebar: Option<Option<SemanticColor>>,
            $(
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $field: Option<$patch_ty>,
            )*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub recipes: Option<RecipePatch>,
        }

        impl ThemePatch {
            pub const fn new() -> Self {
                Self {
                    appearance: None,
                    accent: None,
                    colors: None,
                    titlebar: None,
                    $($field: None,)*
                    recipes: None,
                }
            }

            pub fn is_empty(&self) -> bool {
                self.appearance.is_none()
                    && self.accent.is_none()
                    && self.colors.as_ref().is_none_or(ColorOverrides::is_empty)
                    && self.titlebar.is_none()
                    $(&& self.$field.as_ref().is_none_or($patch_ty::is_empty))*
                    && self.recipes.as_ref().is_none_or(RecipePatch::is_empty)
            }

            $(
                $(
                    #[must_use]
                    pub fn $whole_fn(mut self, value: $tok_ty) -> Self {
                        self.$field = Some($patch_ty::from_tokens(value));
                        self
                    }
                )?

                #[must_use]
                pub fn $patch_fn(mut self, patch: $patch_ty) -> Self {
                    self.$field = Some(match self.$field.take() {
                        Some(prev) => patch.over(&prev),
                        None => patch,
                    });
                    self
                }
            )*

            /// Merge `self` over `outer`: fields set in `self` replace `outer`.
            #[must_use]
            pub fn over(&self, outer: &Self) -> Self {
                Self {
                    appearance: self.appearance.or(outer.appearance),
                    accent: self.accent.or(outer.accent),
                    colors: merge_patch_opt(self.colors.as_ref(), outer.colors.as_ref(), |i, o| {
                        i.over(o)
                    }),
                    titlebar: self.titlebar.or(outer.titlebar),
                    $($field: merge_patch_opt(self.$field.as_ref(), outer.$field.as_ref(), |i, o| i.over(o)),)*
                    recipes: merge_patch_opt(self.recipes.as_ref(), outer.recipes.as_ref(), |i, o| {
                        i.over(o)
                    }),
                }
            }

            fn sections_affected_mask(&self) -> ThemeDependencyMask {
                let mut mask = ThemeDependencyMask::NONE;
                $(
                    if let Some(section) = &self.$field {
                        mask = mask.union(section.affected_mask());
                    }
                )*
                mask
            }

            fn apply_sections_to_definition(&self, out: &mut ThemeDefinition) {
                $(
                    if let Some(section) = &self.$field {
                        out.$def_path $(.$def_sub)* = section.apply(out.$def_path $(.$def_sub)*);
                    }
                )*
            }

            fn apply_sections_to_compiled(&self, out: &mut CompiledTheme) {
                $(
                    if let Some(section) = &self.$field {
                        out.$comp_path $(.$comp_sub)* = section.apply(out.$comp_path $(.$comp_sub)*);
                    }
                )*
            }

            fn describe_section_overrides(&self, out: &mut Vec<(String, String)>) {
                $(
                    if let Some(section) = &self.$field
                        && !section.is_empty()
                    {
                        out.push((stringify!($field).into(), $desc.into()));
                    }
                )*
            }
        }
    };
}

theme_patch_sections! {
    metrics: ThemeMetricsPatch => {
        def: tokens.metrics,
        comp: style_model.metrics,
        desc: "metrics patch",
        patch_fn: with_metrics_patch,
        whole_fn: with_metrics: ThemeMetrics,
    }
    spacing: SpacingPatch => {
        def: tokens.spacing,
        comp: spacing,
        desc: "spacing patch",
        patch_fn: with_spacing_patch,
        whole_fn: with_spacing: SpacingTokens,
    }
    border: BorderPatch => {
        def: tokens.border,
        comp: border,
        desc: "border patch",
        patch_fn: with_border_patch,
        whole_fn: with_border: BorderTokens,
    }
    opacity: OpacityPatch => {
        def: tokens.opacity,
        comp: style_model.opacity,
        desc: "opacity patch",
        patch_fn: with_opacity_patch,
    }
    typography: TypographyPatch => {
        def: typography,
        comp: typography,
        desc: "typography patch",
        patch_fn: with_typography_patch,
        whole_fn: with_typography: TypographyTokens,
    }
    motion: MotionPatch => {
        def: motion,
        comp: motion,
        desc: "motion patch",
        patch_fn: with_motion_patch,
        whole_fn: with_motion: MotionTokens,
    }
    effects: EffectPatch => {
        def: effects,
        comp: effects,
        desc: "effects patch",
        patch_fn: with_effect_patch,
        whole_fn: with_effects: EffectTokens,
    }
    surfaces: SurfacePatch => {
        def: surfaces,
        comp: surfaces,
        desc: "surfaces patch",
        patch_fn: with_surface_patch,
    }
}

impl ThemePatch {
    #[must_use]
    pub fn with_appearance(mut self, appearance: ThemeAppearance) -> Self {
        self.appearance = Some(appearance);
        self
    }

    #[must_use]
    pub fn with_accent(mut self, accent: AccentRamp) -> Self {
        self.accent = Some(accent);
        self
    }

    #[must_use]
    pub fn with_color(mut self, role: SemanticColorRole, color: SemanticColor) -> Self {
        let mut colors = self.colors.take().unwrap_or_default();
        colors.set(role, color);
        self.colors = Some(colors);
        self
    }

    #[must_use]
    pub fn with_colors(mut self, colors: ColorOverrides) -> Self {
        if !colors.is_empty() {
            self.colors = Some(match self.colors.take() {
                Some(prev) => colors.over(&prev),
                None => colors,
            });
        }
        self
    }

    #[must_use]
    pub fn with_titlebar(mut self, titlebar: Option<SemanticColor>) -> Self {
        self.titlebar = Some(titlebar);
        self
    }

    #[must_use]
    pub fn with_recipes(mut self, recipes: RecipePatch) -> Self {
        self.recipes = Some(match self.recipes.take() {
            Some(prev) => recipes.over(&prev),
            None => recipes,
        });
        self
    }

    #[must_use]
    pub fn with_button_variant(self, kind: ButtonKind, variant: ButtonVariantRecipe) -> Self {
        self.with_recipes(RecipePatch {
            button: Some(ButtonRecipePatch::default().with_variant(kind, variant)),
            ..RecipePatch::default()
        })
    }

    #[must_use]
    pub fn with_button_patch(self, button: ButtonRecipePatch) -> Self {
        self.with_recipes(RecipePatch {
            button: Some(button),
            ..RecipePatch::default()
        })
    }

    /// Replace the whole of one named recipe: `with_recipe(InputRecipe { .. })`.
    #[must_use]
    pub fn with_recipe<R: Recipe>(self, recipe: R) -> Self {
        self.with_recipes(RecipePatch::default().with_recipe(recipe))
    }

    /// State some fields of one named recipe and leave its others to the
    /// theme underneath:
    /// `with_recipe_fields(InputRecipeDraft { border: Some(role), ..Default::default() })`.
    #[must_use]
    pub fn with_recipe_fields<D: RecipeDraft>(self, fields: D) -> Self {
        self.with_recipes(RecipePatch::default().with_recipe_fields(fields))
    }

    #[must_use]
    pub fn with_family_recipe(self, id: ComponentRecipeId, recipe: ComponentRecipe) -> Self {
        self.with_recipes(RecipePatch::default().with_family(id, recipe))
    }

    pub fn affected_mask(&self) -> ThemeDependencyMask {
        let mut mask = ThemeDependencyMask::NONE;
        if self.appearance.is_some() {
            mask = mask.union(ThemeDependencyMask::PALETTE);
        }
        if self.accent.is_some() {
            mask = mask.union(ThemeDependencyMask::ACCENT);
        }
        if let Some(colors) = &self.colors {
            for (role, _) in colors.iter() {
                mask = mask.union(ThemeDependencyMask::for_color_role(role));
            }
        }
        if self.titlebar.is_some() {
            mask = mask.union(ThemeDependencyMask::PALETTE);
        }
        mask = mask.union(self.sections_affected_mask());
        if let Some(recipes) = &self.recipes {
            mask = mask.union(recipes.affected_mask());
        }
        mask
    }

    /// Apply onto an authoring [`ThemeDefinition`] (used by `ThemePackage`).
    #[must_use]
    pub fn apply_to_definition(&self, base: &ThemeDefinition) -> ThemeDefinition {
        let mut out = base.clone();
        if let Some(appearance) = self.appearance {
            out.appearance = appearance;
        }
        if let Some(accent) = self.accent {
            out.tokens.foundation.accent = accent;
            out.tokens.palette = out.tokens.palette.with_accent_ramp(accent);
        }
        if let Some(colors) = &self.colors {
            for (role, color) in colors.iter() {
                match role {
                    SemanticColorRole::Titlebar => out.tokens.titlebar = Some(color),
                    SemanticColorRole::OnMedia => out.effects.media_foreground = color,
                    SemanticColorRole::ModalScrim => out.effects.modal_scrim = color,
                    other => {
                        let _ = out.tokens.palette.set(other, color);
                    }
                }
            }
            out.tokens.foundation.accent = AccentRamp::from_palette(&out.tokens.palette);
        }
        if let Some(titlebar) = self.titlebar {
            out.tokens.titlebar = titlebar;
        }
        self.apply_sections_to_definition(&mut out);
        if let Some(recipes) = &self.recipes {
            for &(id, recipe) in &recipes.families {
                out.components.families[id.index()] = ComponentRecipeDraft::all(recipe);
            }
            if let Some(button) = &recipes.button {
                button.apply_to_definition(&mut out.components.button);
            }
            recipes.apply_named_to_definition(&mut out.components);
        }
        if !self.is_empty() {
            out.generation = out.generation.next();
        }
        out
    }

    /// Apply directly onto a [`CompiledTheme`] and validate with the exact same
    /// fail-closed rules as [`ThemeDefinition::compile`]. Used by `ThemeScope`.
    pub fn apply_to_compiled(
        &self,
        base: &CompiledTheme,
    ) -> Result<CompiledTheme, ThemeCompileError> {
        if self.is_empty() {
            return Ok(base.clone());
        }
        let mut out = base.clone();
        if let Some(appearance) = self.appearance {
            out.appearance = appearance;
            out.style_model.theme_appearance = appearance;
        }
        if let Some(accent) = self.accent {
            out.style_model.palette = out.style_model.palette.with_accent_ramp(accent);
        }
        if let Some(colors) = &self.colors {
            out.style_model = out.style_model.with_color_overrides(colors);
            if let Some(on_media) = colors.get(SemanticColorRole::OnMedia) {
                out.effects.media_foreground = on_media;
            }
            if let Some(modal_scrim) = colors.get(SemanticColorRole::ModalScrim) {
                out.effects.modal_scrim = modal_scrim;
            }
        }
        if let Some(titlebar) = self.titlebar {
            out.style_model.titlebar = titlebar.unwrap_or(out.style_model.palette.surface);
        }
        self.apply_sections_to_compiled(&mut out);
        if self.effects.is_some() {
            out.style_model.on_media = out.effects.media_foreground;
            out.style_model.modal_scrim = out.effects.modal_scrim;
        }
        if let Some(recipes) = &self.recipes {
            for &(id, recipe) in &recipes.families {
                out.recipes.set_family(id, recipe);
            }
            if let Some(button) = &recipes.button {
                let next = button.apply_to_compiled(out.recipes.button());
                out.recipes.set_button(next);
            }
            recipes.apply_named_to_compiled(&mut out.recipes);
        }
        out.recipes.resolve_typography(out.typography);
        out.refresh_chrome_radii();
        out.identity.generation = out.identity.generation.next();
        validate_compiled_theme(&out)?;
        Ok(out)
    }

    /// Human-readable list of overridden sections/keys for DevTools diagnostics.
    pub fn describe_overrides(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(appearance) = self.appearance {
            out.push(("appearance".into(), format!("{appearance:?}")));
        }
        if let Some(accent) = self.accent {
            out.push(("accent".into(), format!("{:?}", accent.base)));
        }
        if let Some(colors) = &self.colors {
            for (role, color) in colors.iter() {
                out.push((
                    format!("colors.{role:?}"),
                    format!(
                        "rgba({:.2}, {:.2}, {:.2}, {:.2})",
                        color.r, color.g, color.b, color.a
                    ),
                ));
            }
        }
        if let Some(titlebar) = self.titlebar {
            out.push(("titlebar".into(), format!("{titlebar:?}")));
        }
        self.describe_section_overrides(&mut out);
        if let Some(recipes) = &self.recipes {
            for &(id, _) in &recipes.families {
                out.push((
                    format!("recipes.families.{}", id.name()),
                    "overridden".into(),
                ));
            }
            if let Some(btn) = &recipes.button {
                for &(kind, _) in &btn.variants {
                    out.push((format!("recipes.button.{kind:?}"), "overridden".into()));
                }
                if let Some(inv) = btn.invalid_border {
                    out.push(("recipes.button.invalid_border".into(), format!("{inv:?}")));
                }
            }
            recipes.describe_named(&mut out);
        }
        out
    }
}
