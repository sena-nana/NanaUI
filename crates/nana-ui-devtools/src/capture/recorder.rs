//! Deterministic-clock batch shot recorder.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::agent::AgentError;
use crate::offscreen;

use super::adapter::{CaptureAdapter, CaptureContext, CaptureFrame};
use super::protocol::{
    BatchReport, BatchRequest, CaptureAction, CaptureFormat, ManifestSource, PointerPhaseWire,
    RecordedEvent, ScheduledStep, ShotReport, ShotRequest, SurfaceManifest, SurfaceReport,
    SurfaceRequest,
};

pub fn run_batch_file(
    adapter: &mut dyn CaptureAdapter,
    path: &Path,
) -> Result<BatchReport, AgentError> {
    let raw = fs::read_to_string(path)
        .map_err(|e| AgentError(format!("cannot read batch {}: {e}", path.display())))?;
    let batch: BatchRequest = serde_json::from_str(&raw)
        .map_err(|e| AgentError(format!("invalid batch {}: {e}", path.display())))?;
    run_batch(adapter, &batch)
}

pub fn run_batch(
    adapter: &mut dyn CaptureAdapter,
    batch: &BatchRequest,
) -> Result<BatchReport, AgentError> {
    if batch.schema != 2 {
        return Err(AgentError(format!(
            "unsupported capture batch schema {} (expected 2)",
            batch.schema
        )));
    }
    let mut reports = Vec::with_capacity(batch.shots.len());
    for shot in &batch.shots {
        reports.push(run_shot(adapter, batch, shot)?);
    }
    Ok(BatchReport {
        schema: 2,
        shots: reports,
    })
}

pub(crate) fn expand_steps(steps: &[ScheduledStep]) -> Vec<ScheduledStep> {
    let mut out = Vec::new();
    for step in steps {
        match &step.action {
            CaptureAction::Typing {
                text,
                every_frames,
                emit_key_events,
                surface,
            } => {
                let every = (*every_frames).max(1);
                let base = step.frame;
                if let Some(label) = &step.label {
                    out.push(ScheduledStep {
                        frame: base,
                        action: CaptureAction::Mark {
                            kind: Some(
                                step.event_kind.clone().unwrap_or_else(|| "type".to_owned()),
                            ),
                            label: label.clone(),
                        },
                        label: None,
                        event_kind: None,
                    });
                } else {
                    out.push(ScheduledStep {
                        frame: base,
                        action: CaptureAction::Mark {
                            kind: Some("type".into()),
                            label: "type".into(),
                        },
                        label: None,
                        event_kind: None,
                    });
                }
                for (idx, ch) in text.chars().enumerate() {
                    let frame = base + (idx as u32) * every;
                    out.push(ScheduledStep {
                        frame,
                        action: CaptureAction::Type {
                            text: ch.to_string(),
                            surface: surface.clone(),
                        },
                        label: if *emit_key_events {
                            Some(
                                step.label
                                    .as_deref()
                                    .map(|l| format!("{l}-key"))
                                    .unwrap_or_else(|| "key".to_owned()),
                            )
                        } else {
                            None
                        },
                        event_kind: if *emit_key_events {
                            Some("key".into())
                        } else {
                            None
                        },
                    });
                }
            }
            CaptureAction::Drag {
                from,
                to,
                duration_frames,
                button,
                surface,
            } => {
                let dur = (*duration_frames).max(1);
                let btn = button.unwrap_or(0);
                let mask = match btn {
                    2 => 2,
                    1 => 4,
                    _ => 1,
                };
                out.push(ScheduledStep {
                    frame: step.frame,
                    action: CaptureAction::Pointer {
                        phase: PointerPhaseWire::Down,
                        x: from[0],
                        y: from[1],
                        button: Some(btn),
                        buttons: Some(mask),
                        surface: surface.clone(),
                    },
                    label: step.label.clone(),
                    event_kind: step.event_kind.clone(),
                });
                for k in 1..dur {
                    let t = k as f32 / dur as f32;
                    let x = from[0] + (to[0] - from[0]) * t;
                    let y = from[1] + (to[1] - from[1]) * t;
                    out.push(ScheduledStep {
                        frame: step.frame + k,
                        action: CaptureAction::Pointer {
                            phase: PointerPhaseWire::Move,
                            x,
                            y,
                            button: Some(-1),
                            buttons: Some(mask),
                            surface: surface.clone(),
                        },
                        label: None,
                        event_kind: None,
                    });
                }
                out.push(ScheduledStep {
                    frame: step.frame + dur,
                    action: CaptureAction::Pointer {
                        phase: PointerPhaseWire::Up,
                        x: to[0],
                        y: to[1],
                        button: Some(btn),
                        buttons: Some(0),
                        surface: surface.clone(),
                    },
                    label: None,
                    event_kind: None,
                });
            }
            _ => out.push(step.clone()),
        }
    }
    out.sort_by_key(|s| s.frame);
    out
}

fn default_surfaces(shot: &ShotRequest) -> Vec<SurfaceRequest> {
    if shot.surfaces.is_empty() {
        vec![SurfaceRequest {
            name: "main".into(),
            window: None,
            width: Some(shot.width),
            height: Some(shot.height),
            scale: Some(shot.scale),
            clear: Some(shot.clear),
            format: Some(shot.format),
        }]
    } else {
        shot.surfaces
            .iter()
            .map(|s| SurfaceRequest {
                name: s.name.clone(),
                window: s.window.clone(),
                width: s.width.or(Some(shot.width)),
                height: s.height.or(Some(shot.height)),
                scale: s.scale.or(Some(shot.scale)),
                clear: s.clear.or(Some(shot.clear)),
                format: s.format.or(Some(shot.format)),
            })
            .collect()
    }
}

fn write_capture_frame(
    path: &Path,
    format: CaptureFormat,
    frame: CaptureFrame,
) -> Result<[u32; 2], AgentError> {
    match (format, frame) {
        (CaptureFormat::Webp, CaptureFrame::PainterRgba { size, pixels }) => {
            offscreen::write_painter_webp(path, size, &pixels)
                .map_err(|e| AgentError(e.to_string()))?;
            Ok([size.width, size.height])
        }
        (CaptureFormat::Webp, CaptureFrame::StraightImage(image)) => {
            let size = image.size();
            offscreen::write_webp_with_metadata(path, &image)
                .map_err(|e| AgentError(e.to_string()))?;
            Ok([size.width, size.height])
        }
        (CaptureFormat::Png, CaptureFrame::PainterRgba { size, pixels }) => {
            offscreen::write_painter_png(path, size, &pixels)
                .map_err(|e| AgentError(e.to_string()))?;
            Ok([size.width, size.height])
        }
        (CaptureFormat::Png, CaptureFrame::StraightImage(image)) => {
            let size = image.size();
            offscreen::write_png_with_metadata(path, &image)
                .map_err(|e| AgentError(e.to_string()))?;
            Ok([size.width, size.height])
        }
    }
}

fn default_event_kind(action: &CaptureAction) -> Option<&'static str> {
    match action {
        CaptureAction::Click { .. } => Some("click"),
        CaptureAction::Key { .. } => Some("key"),
        CaptureAction::Type { .. } => Some("type"),
        CaptureAction::Hover { .. } | CaptureAction::Pointer { .. } => Some("mark"),
        _ => None,
    }
}

fn run_shot(
    adapter: &mut dyn CaptureAdapter,
    batch: &BatchRequest,
    shot: &ShotRequest,
) -> Result<ShotReport, AgentError> {
    let fps = shot.fps.max(1);
    let max_frames = shot.duration.max_frames();
    let tail_goal = shot.duration.until_quiescent();
    let steps = expand_steps(&shot.steps);
    let last_step_frame = steps.last().map_or(0, |s| s.frame);
    let surfaces = default_surfaces(shot);

    adapter.begin_shot(shot)?;
    let out_root = Path::new(&shot.out_dir);
    let mut events = Vec::<RecordedEvent>::new();
    let mut prev_t_ms = 0u64;
    let mut step_cursor = 0usize;
    let mut recorded_frames = 0u32;
    let mut surface_sizes: Vec<[u32; 2]> = vec![[0, 0]; surfaces.len()];
    let mut surface_opaques: Vec<bool> = vec![true; surfaces.len()];
    let mut surface_scales: Vec<f32> = vec![shot.scale; surfaces.len()];
    let mut surface_themes = vec![shot.theme; surfaces.len()];
    let mut quiet_tail = 0u32;

    for frame in 0..max_frames {
        let t_ms = (u64::from(frame) * 1000) / u64::from(fps);
        let dt = Duration::from_millis(t_ms.saturating_sub(prev_t_ms));
        prev_t_ms = t_ms;

        adapter.step_to(frame, t_ms, dt, &mut events)?;

        let mut ran_any = false;
        while step_cursor < steps.len() && steps[step_cursor].frame <= frame {
            let step = &steps[step_cursor];
            step_cursor += 1;
            ran_any = true;
            match &step.action {
                CaptureAction::Mark { kind, label } => {
                    events.push(RecordedEvent {
                        t_ms,
                        kind: kind.clone().unwrap_or_else(|| "mark".into()),
                        label: Some(label.clone()),
                    });
                }
                other => {
                    {
                        let mut ctx = CaptureContext {
                            frame,
                            t_ms,
                            fps,
                            events: &mut events,
                        };
                        adapter.run_action(other, &mut ctx)?;
                    }
                    if step.label.is_some() || matches!(other, CaptureAction::Click { .. }) {
                        let kind = step
                            .event_kind
                            .clone()
                            .or_else(|| default_event_kind(other).map(str::to_owned))
                            .or_else(|| step.label.as_ref().map(|_| "mark".to_owned()));
                        if let Some(kind) = kind {
                            events.push(RecordedEvent {
                                t_ms,
                                kind,
                                label: step.label.clone(),
                            });
                        }
                    }
                }
            }
        }

        if ran_any {
            adapter.step_to(frame, t_ms, Duration::ZERO, &mut events)?;
        }

        for (idx, surface) in surfaces.iter().enumerate() {
            let format = surface.format.unwrap_or(shot.format);
            let sdir = out_root.join(&surface.name);
            fs::create_dir_all(&sdir).map_err(|e| AgentError(e.to_string()))?;
            let filename = format!("frame-{frame:04}.{}", format.extension());
            let out = adapter.capture_surface(surface)?;
            surface_opaques[idx] = out.opaque;
            surface_scales[idx] = out.scale;
            if out.theme.is_some() {
                surface_themes[idx] = out.theme;
            }
            surface_sizes[idx] = write_capture_frame(&sdir.join(filename), format, out.frame)?;
        }
        recorded_frames = frame + 1;

        if let Some(tail) = tail_goal
            && frame >= last_step_frame
            && adapter.is_quiescent()
        {
            quiet_tail += 1;
            if quiet_tail > tail {
                break;
            }
        } else {
            quiet_tail = 0;
        }
    }

    adapter.end_shot(shot)?;

    events.sort_by_key(|e| e.t_ms);
    let captured_at = utc_now();
    let source = ManifestSource {
        repo: batch.repo.clone().unwrap_or_else(|| "NanaUI".into()),
        rev: batch.rev.clone().unwrap_or_else(|| "unknown".into()),
        dirty: batch.dirty,
    };

    let mut surface_reports = Vec::with_capacity(surfaces.len());
    for (idx, surface) in surfaces.iter().enumerate() {
        let format = surface.format.unwrap_or(shot.format);
        let sdir = out_root.join(&surface.name);
        let manifest_path = sdir.join("capture.json");
        let name = if surfaces.len() == 1 && surface.name == "main" {
            shot.id.clone()
        } else {
            format!("{}-{}", shot.id, surface.name)
        };
        let manifest = SurfaceManifest {
            schema: 2,
            name,
            format,
            source: source.clone(),
            fps,
            size: surface_sizes[idx],
            scale: surface_scales[idx],
            theme: surface_themes[idx],
            count: recorded_frames,
            alpha: if surface_opaques[idx] {
                "opaque".into()
            } else {
                "straight".into()
            },
            dir: ".".into(),
            pattern: format.pattern().into(),
            events: events.clone(),
            captured_at: captured_at.clone(),
        };
        let json = serde_json::to_string_pretty(&manifest)
            .map_err(|e| AgentError(format!("serialize manifest: {e}")))?;
        fs::write(&manifest_path, json).map_err(|e| AgentError(e.to_string()))?;
        surface_reports.push(SurfaceReport {
            name: surface.name.clone(),
            dir: sdir.to_string_lossy().into_owned(),
            manifest: manifest_path.to_string_lossy().into_owned(),
            count: recorded_frames,
            size: surface_sizes[idx],
            format,
        });
    }

    Ok(ShotReport {
        id: shot.id.clone(),
        out_dir: shot.out_dir.clone(),
        surfaces: surface_reports,
        events,
    })
}

fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
