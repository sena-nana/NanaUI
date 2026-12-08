//! Schema-2 declarative batch capture protocol for NanaUI ↔ NanaPVMaker.

use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};

use crate::agent::protocol::{Target, ThemeName};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureFormat {
    #[default]
    Webp,
    Png,
}

impl CaptureFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Png => "png",
        }
    }

    pub const fn pattern(self) -> &'static str {
        match self {
            Self::Webp => "frame-%04d.webp",
            Self::Png => "frame-%04d.png",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ClearSpec {
    #[default]
    Theme,
    Transparent,
    Rgba([f32; 4]),
}

impl ClearSpec {
    pub fn is_opaque(self) -> bool {
        match self {
            Self::Theme => true,
            Self::Transparent => false,
            Self::Rgba(rgba) => rgba[3] >= 0.999,
        }
    }

    pub fn resolve(self, theme_bg: [f32; 4]) -> [f32; 4] {
        match self {
            Self::Theme => theme_bg,
            Self::Transparent => [0.0, 0.0, 0.0, 0.0],
            Self::Rgba(rgba) => rgba,
        }
    }
}

impl Serialize for ClearSpec {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Theme => serializer.serialize_str("theme"),
            Self::Transparent => serializer.serialize_str("transparent"),
            Self::Rgba(rgba) => rgba.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ClearSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Name(String),
            Rgba([f32; 4]),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Name(s) => match s.as_str() {
                "theme" => Ok(Self::Theme),
                "transparent" => Ok(Self::Transparent),
                other => Err(de::Error::custom(format!(
                    "expected \"theme\", \"transparent\", or [r,g,b,a], got {other:?}"
                ))),
            },
            Raw::Rgba(rgba) => Ok(Self::Rgba(rgba)),
        }
    }
}

fn deserialize_opt_u64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    struct OptU64Visitor;

    impl<'de> Visitor<'de> for OptU64Visitor {
        type Value = Option<u64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("null, integer, or decimal u64 string")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            if v < 0 {
                return Err(E::custom("negative node id"));
            }
            Ok(Some(v as u64))
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            if v.is_empty() {
                return Ok(None);
            }
            v.parse::<u64>()
                .map(Some)
                .map_err(|_| E::custom(format!("invalid u64 string {v:?}")))
        }
    }

    deserializer.deserialize_any(OptU64Visitor)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CaptureTarget {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_u64"
    )]
    pub node: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nth: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
}

impl CaptureTarget {
    pub fn to_agent_target(&self) -> Target {
        Target {
            node: self.node,
            agent_id: self.agent_id.clone(),
            agent_path: self.agent_path.clone(),
            role: self.role.clone(),
            label: self.label.clone(),
            nth: self.nth,
            x: self.x,
            y: self.y,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SurfaceRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<ClearSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<CaptureFormat>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum DurationSpec {
    Frames(u32),
    FramesObj {
        frames: u32,
    },
    UntilQuiescent {
        until_quiescent: bool,
        max_frames: u32,
        #[serde(default)]
        tail_frames: Option<u32>,
    },
}

impl DurationSpec {
    pub fn max_frames(self) -> u32 {
        match self {
            Self::Frames(n) | Self::FramesObj { frames: n } => n.max(1),
            Self::UntilQuiescent { max_frames, .. } => max_frames.max(1),
        }
    }

    pub fn until_quiescent(self) -> Option<u32> {
        match self {
            Self::UntilQuiescent {
                until_quiescent: true,
                tail_frames,
                ..
            } => Some(tail_frames.unwrap_or(6)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PointerPhaseWire {
    Move,
    Down,
    Up,
    Cancel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum CaptureAction {
    Click {
        #[serde(default)]
        target: CaptureTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<i16>,
    },
    Hover {
        #[serde(default)]
        target: CaptureTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Pointer {
        phase: PointerPhaseWire,
        x: f32,
        y: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<i16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        buttons: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Drag {
        from: [f32; 2],
        to: [f32; 2],
        #[serde(default = "default_drag_frames")]
        duration_frames: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<i16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<f32>,
        #[serde(default)]
        dx: f32,
        #[serde(default)]
        dy: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        meta: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Type {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Typing {
        text: String,
        #[serde(default = "default_typing_every")]
        every_frames: u32,
        #[serde(default = "default_true")]
        emit_key_events: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    SetValue {
        target: CaptureTarget,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    SetField {
        target: CaptureTarget,
        field: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Viewport {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    Theme {
        mode: ThemeName,
    },
    Clear {
        clear: ClearSpec,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface: Option<String>,
    },
    WaitQuiescent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_steps: Option<usize>,
    },
    Mark {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        label: String,
    },
    App {
        cmd: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<serde_json::Value>,
    },
}

const fn default_drag_frames() -> u32 {
    10
}

const fn default_typing_every() -> u32 {
    2
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScheduledStep {
    pub frame: u32,
    #[serde(flatten)]
    pub action: CaptureAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_kind: Option<String>,
}

const fn default_fps() -> u32 {
    30
}

const fn default_width() -> u32 {
    1280
}

const fn default_height() -> u32 {
    720
}

const fn default_scale() -> f32 {
    2.0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ShotRequest {
    pub id: String,
    pub out_dir: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    pub duration: DurationSpec,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeName>,
    #[serde(default)]
    pub clear: ClearSpec,
    #[serde(default)]
    pub format: CaptureFormat,
    #[serde(default)]
    pub surfaces: Vec<SurfaceRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<serde_json::Value>,
    #[serde(default)]
    pub steps: Vec<ScheduledStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BatchRequest {
    pub schema: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    #[serde(default)]
    pub dirty: bool,
    pub shots: Vec<ShotRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedEvent {
    pub t_ms: u64,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestSource {
    pub repo: String,
    pub rev: String,
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SurfaceManifest {
    pub schema: u32,
    pub name: String,
    pub format: CaptureFormat,
    pub source: ManifestSource,
    pub fps: u32,
    pub size: [u32; 2],
    pub scale: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeName>,
    pub count: u32,
    pub alpha: String,
    pub dir: String,
    pub pattern: String,
    pub events: Vec<RecordedEvent>,
    #[serde(rename = "capturedAt")]
    pub captured_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SurfaceReport {
    pub name: String,
    pub dir: String,
    pub manifest: String,
    pub count: u32,
    pub size: [u32; 2],
    pub format: CaptureFormat,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ShotReport {
    pub id: String,
    pub out_dir: String,
    pub surfaces: Vec<SurfaceReport>,
    pub events: Vec<RecordedEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BatchReport {
    pub schema: u32,
    pub shots: Vec<ShotReport>,
}
