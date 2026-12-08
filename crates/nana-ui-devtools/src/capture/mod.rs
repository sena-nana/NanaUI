//! Declarative schema-2 batch offscreen capture protocol & deterministic recorder.

pub mod adapter;
pub mod protocol;
pub mod recorder;

#[cfg(feature = "headless-host")]
pub use adapter::apply_action_to_headless_host;
pub use adapter::{
    CaptureAdapter, CaptureContext, CaptureFrame, CaptureOutput, RuntimeDocumentCaptureAdapter,
    advance_runtime_session, apply_action_to_runtime_session,
};
pub use protocol::{
    BatchReport, BatchRequest, CaptureAction, CaptureFormat, CaptureTarget, ClearSpec,
    DurationSpec, ManifestSource, PointerPhaseWire, RecordedEvent, ScheduledStep, ShotReport,
    ShotRequest, SurfaceManifest, SurfaceReport, SurfaceRequest,
};
pub use recorder::{run_batch, run_batch_file};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{RuntimeAgentSession, fixtures};
    use crate::offscreen::pixels_available;

    #[test]
    fn capture_target_accepts_string_and_number_u64_node_ids() {
        let json = r#"{
            "schema": 2,
            "shots": [{
                "id": "t1",
                "out_dir": "out",
                "duration": 5,
                "steps": [
                    { "frame": 1, "action": "click", "target": { "node": "9007199254740993" } },
                    { "frame": 2, "action": "click", "target": { "node": 42 } }
                ]
            }]
        }"#;
        let batch: BatchRequest = serde_json::from_str(json).expect("batch json");
        assert_eq!(batch.shots[0].steps.len(), 2);
        match &batch.shots[0].steps[0].action {
            CaptureAction::Click { target, .. } => {
                assert_eq!(target.node, Some(9_007_199_254_740_993))
            }
            other => panic!("unexpected action {other:?}"),
        }
        match &batch.shots[0].steps[1].action {
            CaptureAction::Click { target, .. } => assert_eq!(target.node, Some(42)),
            other => panic!("unexpected action {other:?}"),
        }
    }

    #[test]
    fn expands_typing_and_drag_actions_deterministically() {
        let steps = vec![
            ScheduledStep {
                frame: 4,
                action: CaptureAction::Typing {
                    text: "abc".into(),
                    every_frames: 2,
                    emit_key_events: true,
                    surface: None,
                },
                label: Some("msg".into()),
                event_kind: None,
            },
            ScheduledStep {
                frame: 20,
                action: CaptureAction::Drag {
                    from: [0.0, 0.0],
                    to: [100.0, 50.0],
                    duration_frames: 4,
                    button: None,
                    surface: None,
                },
                label: Some("drag".into()),
                event_kind: None,
            },
        ];
        let expanded = recorder::expand_steps(&steps);
        assert_eq!(expanded.len(), 4 + 5);
        assert_eq!(expanded[0].frame, 4);
        assert_eq!(expanded[1].frame, 4);
        assert_eq!(expanded[2].frame, 6);
        assert_eq!(expanded[3].frame, 8);
        assert_eq!(expanded[4].frame, 20);
        assert_eq!(expanded[8].frame, 24);
    }

    #[test]
    fn counter_fixture_captures_lossless_webp_sequence_and_reflects_click() {
        if !pixels_available() {
            return;
        }
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "nana-ui-capture-counter-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let batch = BatchRequest {
            schema: 2,
            repo: Some("NanaUI".into()),
            rev: Some("test".into()),
            dirty: false,
            shots: vec![ShotRequest {
                id: "counter".into(),
                out_dir: dir.to_string_lossy().into_owned(),
                fps: 30,
                duration: DurationSpec::Frames(8),
                width: 480,
                height: 320,
                scale: 1.0,
                theme: Some(crate::agent::ThemeName::Light),
                clear: ClearSpec::Theme,
                format: CaptureFormat::Webp,
                surfaces: Vec::new(),
                setup: Some(serde_json::json!({ "fixture": "counter" })),
                steps: vec![ScheduledStep {
                    frame: 3,
                    action: CaptureAction::Click {
                        target: CaptureTarget {
                            agent_path: Some("increment".into()),
                            ..Default::default()
                        },
                        surface: None,
                        button: None,
                    },
                    label: Some("inc".into()),
                    event_kind: Some("click".into()),
                }],
            }],
        };
        let mut adapter = RuntimeDocumentCaptureAdapter::new(|shot| {
            let fixture = shot
                .setup
                .as_ref()
                .and_then(|v| v.get("fixture"))
                .and_then(|v| v.as_str())
                .unwrap_or("counter");
            let doc = fixtures::build(fixture)
                .ok_or_else(|| crate::agent::AgentError(format!("unknown fixture {fixture}")))?;
            RuntimeAgentSession::new_scaled(doc, shot.width, shot.height, shot.scale)
        });
        let report = run_batch(&mut adapter, &batch).expect("capture batch");
        assert_eq!(report.shots[0].surfaces[0].count, 8);
        assert_eq!(report.shots[0].events.len(), 1);
        assert_eq!(report.shots[0].events[0].t_ms, 100);

        let surface_dir = dir.join("main");
        assert!(surface_dir.join("capture.json").is_file());
        let f0 = image::open(surface_dir.join("frame-0000.webp"))
            .expect("frame 0")
            .into_rgba8()
            .into_raw();
        let f7 = image::open(surface_dir.join("frame-0007.webp"))
            .expect("frame 7")
            .into_rgba8()
            .into_raw();
        assert_ne!(f0, f7, "counter click must update rendered WebP pixels");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
