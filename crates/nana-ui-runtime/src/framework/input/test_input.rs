//! Gestures routed as canonical events, for tests that press, drag and type.
//!
//! [`TestInput`] dispatches one gesture into one document, but every gesture
//! becomes canonical events stamped and routed exactly as a headless host
//! routes them. This crate's routing tests use it, and crates whose components
//! hold the same routes (`nana-ui-widgets`, `nana-ui-shell`,
//! `nana-ui-code-editor`) reach it as `__framework::test_input` behind the
//! `test-support` feature, which only a dev-dependency turns on.

use std::borrow::Cow;
use std::time::Duration;

use nana_ui_input::{
    CommittedText, CompositionInput, HeadlessHostServices, InputDisposition, InputModifiers,
    InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerId, PointerInput,
    PointerPhase, PointerType, WheelInput, WheelUnit,
};

use super::dispatch::reborrow_text_shaper;
use super::{HeadlessInput, InputRouteError, InputRouteOutcome};
use crate::{AppContext, DocumentId, FrameworkError, TextShaper};

/// One thing a fixture does to a document, as a host would deliver it.
#[derive(Debug, Clone)]
pub enum Gesture {
    Event(InputPayload),
    /// A key press and the text it types: the key, then the text naming it.
    Key {
        key: KeyInput,
        text: Option<String>,
    },
}

impl From<InputPayload> for Gesture {
    fn from(payload: InputPayload) -> Self {
        Self::Event(payload)
    }
}

pub struct PointerFixture {
    pub phase: PointerPhase,
    pub pointer_id: u64,
    pub pointer_type: PointerType,
    pub x: f32,
    pub y: f32,
    pub screen_x: f32,
    pub screen_y: f32,
    pub button: i16,
    pub buttons: u16,
    pub pressure: f32,
    pub tangential_pressure: f32,
    pub tilt_x: i16,
    pub tilt_y: i16,
    pub twist: u16,
    pub is_primary: bool,
    pub activation_click: bool,
    pub modifiers: InputModifiers,
}

impl From<PointerFixture> for Gesture {
    fn from(fixture: PointerFixture) -> Self {
        Self::Event(InputPayload::Pointer(PointerInput {
            phase: fixture.phase,
            pointer_id: PointerId(fixture.pointer_id),
            pointer_type: fixture.pointer_type,
            x: fixture.x,
            y: fixture.y,
            screen_x: fixture.screen_x,
            screen_y: fixture.screen_y,
            button: fixture.button,
            buttons: fixture.buttons,
            pressure: fixture.pressure,
            tangential_pressure: fixture.tangential_pressure,
            tilt_x: fixture.tilt_x,
            tilt_y: fixture.tilt_y,
            twist: fixture.twist,
            is_primary: fixture.is_primary,
            activation_click: fixture.activation_click,
            click_count: u8::from(fixture.phase == PointerPhase::Down),
            modifiers: fixture.modifiers,
        }))
    }
}

pub struct KeyFixture {
    pub pressed: bool,
    pub key: String,
    pub text: Option<String>,
    pub code: String,
    pub repeat: bool,
    pub modifiers: InputModifiers,
}

impl From<KeyFixture> for Gesture {
    fn from(fixture: KeyFixture) -> Self {
        let key = KeyInput {
            physical: PhysicalKey(Cow::Owned(fixture.code)),
            logical: LogicalKey(Cow::Owned(fixture.key)),
            state: if fixture.pressed {
                KeyState::Pressed
            } else {
                KeyState::Released
            },
            repeat: fixture.repeat,
            modifiers: fixture.modifiers,
        };
        if fixture.pressed {
            Self::Key {
                key,
                text: fixture.text,
            }
        } else {
            Self::Event(InputPayload::Key(key))
        }
    }
}

pub struct WheelFixture {
    pub x: f32,
    pub y: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    pub line_delta: bool,
    pub modifiers: InputModifiers,
}

impl From<WheelFixture> for Gesture {
    fn from(fixture: WheelFixture) -> Self {
        Self::Event(InputPayload::Wheel(WheelInput {
            pointer_id: PointerId(1),
            x: fixture.x,
            y: fixture.y,
            delta_x: fixture.delta_x,
            delta_y: fixture.delta_y,
            unit: if fixture.line_delta {
                WheelUnit::Lines
            } else {
                WheelUnit::Pixels
            },
            modifiers: fixture.modifiers,
        }))
    }
}

/// Dispatch gestures into whichever document a fixture names, through a
/// headless source bound to it. The clipboard is the headless host's.
#[derive(Default)]
pub struct TestInput {
    bound: Option<(DocumentId, HeadlessInput)>,
    pub services: HeadlessHostServices,
}

impl TestInput {
    pub fn with_clipboard(text: &str) -> Self {
        let mut input = Self::default();
        input.services.set_clipboard(Some(text.to_owned()));
        input
    }

    pub fn clipboard(&self) -> Option<&str> {
        self.services.clipboard()
    }

    pub fn set_clipboard(&mut self, text: &str) {
        self.services.set_clipboard(Some(text.to_owned()));
    }

    pub fn source(&mut self, context: &mut AppContext, document: DocumentId) -> &mut HeadlessInput {
        if self
            .bound
            .as_ref()
            .is_none_or(|(bound, _)| *bound != document)
        {
            self.bound = Some((document, HeadlessInput::bind(context, document)));
        }
        &mut self.bound.as_mut().expect("bound above").1
    }

    pub fn dispatch(
        &mut self,
        context: &mut AppContext,
        document: DocumentId,
        gesture: &Gesture,
    ) -> Result<InputDisposition, FrameworkError> {
        self.dispatch_with_shaper(context, document, gesture, Duration::ZERO, None)
    }

    pub fn dispatch_at(
        &mut self,
        context: &mut AppContext,
        document: DocumentId,
        gesture: &Gesture,
        now: Duration,
    ) -> Result<InputDisposition, FrameworkError> {
        self.dispatch_with_shaper(context, document, gesture, now, None)
    }

    /// Routes at `now`, or at the source's last time when a fixture steps
    /// back: routing rejects a timestamp that regresses.
    pub fn dispatch_with_shaper(
        &mut self,
        context: &mut AppContext,
        document: DocumentId,
        gesture: &Gesture,
        now: Duration,
        mut shaper: Option<&mut dyn TextShaper>,
    ) -> Result<InputDisposition, FrameworkError> {
        let source = self.source(context, document);
        source.set_now(now.max(source.now()));
        match gesture {
            Gesture::Event(payload) => {
                let event = source.stamp(payload.clone());
                disposition(context.route_input(
                    &event,
                    &mut self.services,
                    reborrow_text_shaper(&mut shaper),
                ))
            }
            Gesture::Key { key, text } => {
                let key_event = source.stamp(InputPayload::Key(key.clone()));
                let sequence = key_event.metadata.sequence;
                let text_event = text.as_ref().filter(|text| !text.is_empty()).map(|text| {
                    source.stamp(InputPayload::Text(CommittedText {
                        text: text.clone(),
                        key: Some(sequence),
                    }))
                });
                let pressed = disposition(context.route_input(
                    &key_event,
                    &mut self.services,
                    reborrow_text_shaper(&mut shaper),
                ))?;
                let Some(text_event) = text_event else {
                    return Ok(pressed);
                };
                let typed = disposition(context.route_input(
                    &text_event,
                    &mut self.services,
                    reborrow_text_shaper(&mut shaper),
                ))?;
                Ok(InputDisposition {
                    handled: pressed.handled || typed.handled,
                    prevent_default: pressed.prevent_default || typed.prevent_default,
                    claimed: false,
                })
            }
        }
    }

    pub fn dispatch_ime(
        &mut self,
        context: &mut AppContext,
        document: DocumentId,
        composition: &CompositionInput,
    ) -> Result<InputDisposition, FrameworkError> {
        self.dispatch(
            context,
            document,
            &Gesture::from(InputPayload::Composition(composition.clone())),
        )
    }
}

fn disposition(
    routed: Result<InputRouteOutcome, InputRouteError>,
) -> Result<InputDisposition, FrameworkError> {
    match routed {
        Ok(outcome) => Ok(outcome.disposition()),
        Err(InputRouteError::Dispatch(error)) => Err(error),
        Err(rejected) => panic!("routing rejected a fixture event: {rejected}"),
    }
}
