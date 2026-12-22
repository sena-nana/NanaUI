//! Declarative element builders, field writers, extension traits, and
//! control inspection/editing hooks for shell components.

use std::panic::Location;
use std::sync::Arc;

use nana_ui_core::{CardKind, ControlSize};
use nana_ui_runtime::__framework::hooks::ControlFields;
use nana_ui_runtime::__framework::{FieldText, cx_view_is};
use nana_ui_runtime::view::{
    El, FieldWrite, IntoProp, NodeBindings, PropSource, StyledComponent, widget,
};
use nana_ui_runtime::{Entity, NodeStyle, RowToolsPresence, RowToolsRest};

use crate::{
    AppTitleBar, CollapsibleHeaderChrome, DisclosurePlacement, HintPlacement, Panel, PanelEdge,
    PanelResized, SettingsCard, SettingsGroup, SidebarRow, SidebarRowState, SidebarRowTone,
};

macro_rules! controls {
    ($(
        $tag:ident => $function:ident ($($argument:ident: $kind:ident),*) $([$($flag:ident),*])? for $component:ident {
            $($field:ident: $ty:ty = $write:ident),* $(,)?
        }
        $(on { $($on:ident: $on_event:ident),* $(,)? })?
        $(with { $($with:ident: $with_event:ident),* $(,)? })?
        $(model $model:ident: $model_ty:ty => $model_event:ident |$event:ident| $from_event:expr)?
        ;
    )*) => {
        pub mod generated {
            use super::*;

            $(
            #[allow(non_camel_case_types)]
            pub mod $function {
                use super::*;

                $(
                    pub struct $field;
                )*

                pub trait ElExt<K>: Sized {
                    $(
                        fn $field(self, value: impl IntoProp<$ty>) -> Self;
                    )*
                    $($(
                        fn $on(self, handler: impl FnMut() + Send + 'static) -> Self;
                    )*)?
                    $($(
                        fn $with(self, handler: impl FnMut(&$with_event) + Send + 'static) -> Self;
                    )*)?
                }

                impl<K> ElExt<K> for El<$component, K> {
                    $(
                        #[track_caller]
                        fn $field(self, value: impl IntoProp<$ty>) -> Self {
                            self.prop::<$ty, $field>(value)
                        }
                    )*
                    $($(
                        fn $on(self, mut handler: impl FnMut() + Send + 'static) -> Self {
                            self.on(move |_: &$on_event| handler())
                        }
                    )*)?
                    $($(
                        fn $with(self, handler: impl FnMut(&$with_event) + Send + 'static) -> Self {
                            self.on(handler)
                        }
                    )*)?
                }
            }
            )*
        }

        $(
        $(
            impl FieldWrite<$component, $ty> for generated::$function::$field {
                const FIELD: &'static str = concat!(stringify!($component), ".", stringify!($field));

                fn write(target: &mut $component, value: $ty) {
                    controls!(@write $write target, value, $field)
                }

                fn differs(target: &$component, value: &$ty) -> bool {
                    controls!(@differs $write target, value, $field)
                }
            }
        )*

        impl StyledComponent for $component {
            fn node_style(&self) -> &NodeStyle {
                &self.style
            }

            fn node_style_mut(&mut self) -> &mut NodeStyle {
                &mut self.style
            }
        }
        )*
    };
    (@write set $target:ident, $value:ident, $field:ident) => {
        $target.$field = $value
    };
    (@differs set $target:ident, $value:ident, $field:ident) => {
        $target.$field != *$value
    };
}

nana_ui_view_schema::for_each_shell_control!(controls);

#[track_caller]
pub fn panel(label: impl IntoProp<Arc<str>>) -> El<Panel> {
    use generated::panel::ElExt as _;
    widget(Panel::new("")).label(label)
}

#[track_caller]
pub fn settings_card(title: impl IntoProp<Arc<str>>) -> El<SettingsCard> {
    use generated::settings_card::ElExt as _;
    widget(SettingsCard::new("")).title(title)
}

#[track_caller]
pub(crate) fn settings_group() -> El<SettingsGroup> {
    widget(SettingsGroup::new())
}

#[track_caller]
pub fn sidebar_row(label: impl IntoProp<Arc<str>>) -> El<SidebarRow> {
    use generated::sidebar_row::ElExt as _;
    widget(SidebarRow::new("")).label(label)
}

#[track_caller]
pub fn app_title_bar(title: impl IntoProp<Arc<str>>) -> El<AppTitleBar> {
    use generated::app_title_bar::ElExt as _;
    widget(AppTitleBar::new("")).title(title)
}

pub mod fields {
    pub use super::super::settings::{settings_collapsible_card, settings_row};
    pub use super::generated::*;

    #[doc(hidden)]
    pub mod __el {
        pub use super::__el_public::*;
    }

    #[doc(hidden)]
    pub mod __el_public {
        use std::sync::Arc;

        use nana_ui_runtime::view::{El, IntoProp};

        use crate::{AppTitleBar, Panel, SettingsCard, SettingsGroup, SidebarRow};

        #[track_caller]
        pub fn panel(label: impl IntoProp<Arc<str>>) -> El<Panel> {
            super::super::panel(label)
        }

        #[track_caller]
        pub fn settings_card(title: impl IntoProp<Arc<str>>) -> El<SettingsCard> {
            super::super::settings_card(title)
        }

        #[track_caller]
        pub fn settings_group() -> El<SettingsGroup> {
            super::super::settings_group()
        }

        #[track_caller]
        pub fn sidebar_row(label: impl IntoProp<Arc<str>>) -> El<SidebarRow> {
            super::super::sidebar_row(label)
        }

        #[track_caller]
        pub fn app_title_bar(title: impl IntoProp<Arc<str>>) -> El<AppTitleBar> {
            super::super::app_title_bar(title)
        }
    }
}

macro_rules! shell_const_props {
    ($($from:ty => $to:ty, |$value:ident| $convert:expr;)*) => {$(
        impl IntoProp<$to> for $from {
            fn bind_field<C: 'static, W: FieldWrite<C, $to> + 'static>(
                self,
                target: &mut C,
                _: &mut NodeBindings<C>,
                _: &'static Location<'static>,
            ) {
                let $value = self;
                W::write(target, $convert);
            }

            fn into_source(self) -> PropSource<$to> {
                let $value = self;
                PropSource::Const($convert)
            }
        }
    )*};
}

shell_const_props! {
    PanelEdge => PanelEdge, |v| v;
    HintPlacement => Option<HintPlacement>, |v| Some(v);
    SidebarRowState => SidebarRowState, |v| v;
    SidebarRowTone => SidebarRowTone, |v| v;
    CollapsibleHeaderChrome => CollapsibleHeaderChrome, |v| v;
    DisclosurePlacement => DisclosurePlacement, |v| v;
}

macro_rules! edited_in_code {
    ($($ty:ty),*) => {$(
        impl FieldText for $ty {
            fn parse(_: &str) -> Result<Self, String> {
                Err(concat!("`", stringify!($ty), "` is edited in code, not as text").into())
            }
        }
    )*};
}

edited_in_code!(
    PanelEdge,
    HintPlacement,
    SidebarRowState,
    SidebarRowTone,
    CollapsibleHeaderChrome,
    DisclosurePlacement
);

trait ShellFieldText: Sized {
    fn parse_shell_field(text: &str) -> Result<Self, String>;
}

macro_rules! forward_field_text {
    ($($ty:ty),* $(,)?) => {$(
        impl ShellFieldText for $ty {
            fn parse_shell_field(text: &str) -> Result<Self, String> {
                <$ty as FieldText>::parse(text)
            }
        }
    )*};
}

forward_field_text!(
    Arc<str>,
    CardKind,
    PanelEdge,
    Option<(f32, f32)>,
    bool,
    u16,
    ControlSize,
    f32,
    SidebarRowState,
    SidebarRowTone,
    Option<bool>,
    RowToolsRest,
    RowToolsPresence,
);

impl ShellFieldText for Option<HintPlacement> {
    fn parse_shell_field(_: &str) -> Result<Self, String> {
        Err("`Option<HintPlacement>` is edited in code, not as text".into())
    }
}

macro_rules! control_fields {
    ($(
        $tag:ident => $function:ident ($($argument:ident: $kind:ident),*) $([$($flag:ident),*])? for $component:ident {
            $($field:ident: $ty:ty = $write:ident),* $(,)?
        }
        $(on { $($on:ident: $on_event:ident),* $(,)? })?
        $(with { $($with:ident: $with_event:ident),* $(,)? })?
        $(model $model:ident: $model_ty:ty => $model_event:ident |$event:ident| $from_event:expr)?
        ;
    )*) => {
        /// Each control's fields as text, one static per type so a program
        /// links those of the types it creates ([`TypeBehavior::control`]).
        ///
        /// [`TypeBehavior::control`]: nana_ui_runtime::scene_contract::TypeBehavior::control
        #[allow(non_upper_case_globals)]
        pub(crate) mod control_fields {
            use super::*;

            $(
            pub(crate) static $component: ControlFields = ControlFields {
                inspect: |view| {
                    let control = view.downcast_ref::<super::$component>()?;
                    let _ = control;
                    Some((
                        stringify!($tag),
                        vec![$((
                            stringify!($field),
                            format!("{:?}", &control.$field),
                        )),*],
                    ))
                },
                edit: |cx, node, field, text| {
                    if !cx_view_is::<super::$component>(cx, node) {
                        return None;
                    }
                    Some(match field {
                        $(stringify!($field) => <$ty as ShellFieldText>::parse_shell_field(text).and_then(|value| {
                            cx.update_component(Entity::<super::$component>::from_stable_id(node), |control, _| {
                                <generated::$function::$field as FieldWrite<super::$component, $ty>>::write(control, value)
                            })
                            .map_err(|error| error.to_string())
                        }),)*
                        other => Err(format!(
                            "`<{}>` has no field `{other}`",
                            stringify!($tag)
                        )),
                    })
                },
            };
            )*
        }

        #[cfg(test)]
        #[test]
        fn every_control_of_the_table_carries_its_fields() {
            use nana_ui_runtime::ComponentView;
            $(
            let control = <$component as ComponentView>::BEHAVIOR
                .control
                .expect(concat!(stringify!($component), "::BEHAVIOR names its control fields"));
            assert!(std::ptr::eq(control, &control_fields::$component));
            )*
        }
    };
}

nana_ui_view_schema::for_each_shell_control!(control_fields);
