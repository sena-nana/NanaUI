//! Routing tests: canonical events through the one input path.
//!
//! [`TestInput`] keeps the shape most fixtures were written in, dispatching
//! one gesture into one document, but every gesture becomes canonical events
//! stamped and routed exactly as a headless host routes them.

use std::time::Duration;

use nana_ui_input::{
    CommittedText, CompositionInput, HeadlessHostServices, InputDisposition, InputModifiers,
    InputPayload, KeyInput, KeyState, PointerId, PointerInput, PointerPhase, PointerType,
    WheelInput, WheelUnit,
};

use super::test_input::{Gesture, KeyFixture, PointerFixture, TestInput, WheelFixture};
use super::*;

/// A pointer sample, spelled with every field the way fixtures set them.
macro_rules! pointer_fixture {
    ($($field:tt)*) => {
        Gesture::from(PointerFixture { $($field)* })
    };
}

/// A key press or release and, for a press, the text it types.
macro_rules! key_fixture {
    ($($field:tt)*) => {
        Gesture::from(KeyFixture { $($field)* })
    };
}

/// A wheel delta at a point.
macro_rules! wheel_fixture {
    ($($field:tt)*) => {
        Gesture::from(WheelFixture { $($field)* })
    };
}

mod action_menu_items;
mod claim;
mod cut_text;
mod dispatch;
mod hover_card;
mod menu_keys;
mod pointer_gestures;
mod popover_trigger;
mod press_and_wheel;
mod router;
mod row_tools;
mod scrollbar_lane;
mod select_menu;
mod submenu;
mod tooltip;
