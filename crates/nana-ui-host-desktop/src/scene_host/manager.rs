//! Core `WindowManager` lifecycle, image-target index, program context, and command routing.

use super::*;
use crate::runtime_host::with_notifications;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::runtime_host::with_surface_instance;
use crate::winit_input::{ScreenSpace, system_appearance_from_winit};
use nana_ui_renderer::__framework::{
    new_program_context, pack_linear, program_context_with_content_zoom,
    program_context_with_gpu_adapters, program_context_with_high_contrast,
    program_context_with_presentation_work, program_context_with_reduced_motion,
    program_context_with_reduced_transparency, program_context_with_shadow_work,
    program_context_with_store, program_context_with_text_scale, program_context_with_windows,
};
use nana_ui_renderer::WindowCursor;

impl<Program: RuntimeProgram> Drop for WindowManager<Program> {
    fn drop(&mut self) {
        // App destructors may join workers waiting for window requests. Resolve
        // those requests before Rust drops `program` (the first field).
        self.window_requests.take();
        // Shutdown is the bounded final-flush lane. Normal UI updates only
        // advance the coordinator generation and never synchronously flush.
        let _ = self.store.flush();
        if let Some(cache) = &mut self.pipeline_cache {
            cache.finish();
        }
    }
}

#[allow(clippy::type_complexity)]
pub(super) fn replace_image_target_index<At>(
    targets: &mut HashMap<Arc<str>, HashSet<WindowId>>,
    window_keys: &mut HashMap<WindowId, (At, Arc<[Arc<str>]>)>,
    id: WindowId,
    at: At,
    keys: Arc<[Arc<str>]>,
) {
    let previous = window_keys
        .insert(id, (at, Arc::clone(&keys)))
        .map(|(_, urls)| urls);
    if let Some(previous) = previous {
        for key in previous.iter() {
            if let Some(ids) = targets.get_mut(key) {
                ids.remove(&id);
                if ids.is_empty() {
                    targets.remove(key);
                }
            }
        }
    }
    for key in keys.iter() {
        targets.entry(Arc::clone(key)).or_default().insert(id);
    }
}

#[allow(clippy::type_complexity)]
pub(super) fn remove_image_target_index<At>(
    targets: &mut HashMap<Arc<str>, HashSet<WindowId>>,
    window_keys: &mut HashMap<WindowId, (At, Arc<[Arc<str>]>)>,
    id: WindowId,
) {
    let Some((_, previous)) = window_keys.remove(&id) else {
        return;
    };
    for key in previous.iter() {
        if let Some(ids) = targets.get_mut(key) {
            ids.remove(&id);
            if ids.is_empty() {
                targets.remove(key);
            }
        }
    }
}

/// Whether what a window keeps of a list a scene's frame plan makes from its
/// primitives (the URLs it draws images from, the texture slots it samples)
/// is still that list.
///
/// A list made from primitives is what it was while what the scene draws is
/// ([`nana_ui_scene::SceneChanges::DRAWN`]): presentation restarting lists
/// nothing anew. Where the scene was written and lists the same things, what
/// is kept is good and is marked as of now. `Err` carries where the scene
/// stands, to keep beside the list that replaces the one kept.
pub(super) fn scene_list_is_kept<K: PartialEq>(
    kept: Option<(&mut nana_ui_scene::SceneChangeStamp, &[K])>,
    scene: &nana_ui_scene::UiScene,
    listed: &[K],
) -> Result<(), nana_ui_scene::SceneChangeStamp> {
    let drawn = scene.change_stamp(nana_ui_scene::SceneChanges::DRAWN);
    let Some((kept_at, kept)) = kept else {
        return Err(drawn);
    };
    if *kept_at == drawn {
        return Ok(());
    }
    if std::ptr::eq(kept, listed) || kept == listed {
        *kept_at = drawn;
        return Ok(());
    }
    Err(drawn)
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// Updates the per-URL window wake index from the scene's precomputed
    /// `FramePlan::image_urls()`, skipping unchanged scene instances and URL
    /// slices with zero primitive scans or `HashSet<String>` allocations.
    pub(super) fn update_image_targets(
        &mut self,
        id: WindowId,
        scene: &nana_ui_scene::UiScene,
        plan: Option<&nana_ui_scene::FramePlan>,
    ) {
        let Some(plan) = plan else {
            return;
        };
        let keys = &plan.image_urls;
        let kept = self
            .image_window_keys
            .get_mut(&id)
            .map(|(at, urls)| (at, &**urls));
        let Err(drawn) = scene_list_is_kept(kept, scene, keys) else {
            return;
        };
        let keys = Arc::clone(keys);
        if let Ok(mut targets) = self.image_targets.lock() {
            replace_image_target_index(&mut targets, &mut self.image_window_keys, id, drawn, keys);
        } else {
            self.image_window_keys.insert(id, (drawn, keys));
        }
    }

    /// The context of a hook that belongs to no window (`wake`, a launch
    /// request, a notification event): the lowest open window's.
    pub(super) fn context(&self) -> RuntimeProgramContext<Program::Message> {
        self.context_for(
            self.window_contexts
                .keys()
                .copied()
                .min()
                .unwrap_or(WindowId::PRIMARY),
        )
    }

    pub(super) fn context_for(&self, id: WindowId) -> RuntimeProgramContext<Program::Message> {
        let context = program_context(
            Arc::clone(&self.driver.dispatch),
            &self.graphics,
            id,
            self.geometry_of(id),
            self.driver.tasks.clone(),
            self.presentation_of(id),
            self.composition_work_of(id),
            self.window(id)
                .and_then(|w| w.theme())
                .map(system_appearance_from_winit),
            &self.startup.handle,
        );
        let context = program_context_with_windows(context, &self.windows);
        let context = with_notifications(context, &self.notifications).with_window_tag(
            self.window_contexts
                .get(&id)
                .and_then(|host| host.settings.tag.clone()),
        );
        let context = program_context_with_reduced_motion(context, self.reduced_motion);
        let context = program_context_with_high_contrast(context, self.high_contrast);
        let context = program_context_with_reduced_transparency(context, self.reduced_transparency);
        let context = program_context_with_text_scale(context, self.text_scale);
        let context = program_context_with_content_zoom(context, self.content_zoom_of(id));
        let context = program_context_with_presentation_work(
            context,
            self.last_presentation_work
                .get(&id)
                .copied()
                .unwrap_or_default(),
        );
        let context = program_context_with_shadow_work(
            context,
            self.window_contexts
                .get(&id)
                .map(|host| crate::window_shadow::work(&host.shadow))
                .unwrap_or_default(),
        );
        program_context_with_store(context, Arc::clone(&self.program_store))
    }

    pub(super) fn apply_update(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        update: RuntimeProgramUpdate,
        painting: Option<WindowId>,
    ) -> bool {
        if self.shutting_down {
            return false;
        }
        let mut dirty = update.exit
            || !update.window_commands.is_empty()
            || !matches!(update.redraw, RuntimeRedraw::None);
        if update.exit {
            self.shutting_down = true;
            self.close_launches();
            self.window_requests.take();
            self.browsers.clear();
            self.web_surfaces.clear();
            self.close_all_file_dialogs();
            self.close_all_color_samplers();
            let ids = self.known_window_ids();
            for id in ids {
                self.close_window(event_loop, id);
            }
            if !self.embedded {
                event_loop.exit();
            }
            self.quit.left();
            return true;
        }
        for command in update.window_commands {
            self.apply_window_command(event_loop, command);
            if event_loop.exiting() {
                return true;
            }
        }
        self.reconcile_browser_lifetimes();
        self.sync_web_surfaces();
        for id in self.known_window_ids() {
            self.sync_window_output(id);
        }
        for id in windows_to_redraw(update.redraw, &self.known_window_ids()) {
            if painting == Some(id) {
                continue;
            }
            self.request_redraw(id);
        }
        if self.request_reactive_redraws(painting) {
            dirty = true;
        }
        dirty
    }

    pub(super) fn request_reactive_redraws(&mut self, painting: Option<WindowId>) -> bool {
        let mut requested = false;
        for id in self.known_window_ids() {
            if painting != Some(id)
                && self
                    .program
                    .read_document(id, |document| document.context().has_pending_reactive())
                    .unwrap_or(false)
            {
                self.request_redraw(id);
                requested = true;
            }
        }
        requested
    }

    pub(super) fn known_window_ids(&self) -> Vec<WindowId> {
        self.window_contexts.keys().copied().collect()
    }

    pub(super) fn window(&self, id: WindowId) -> Option<&Arc<dyn winit::window::Window>> {
        self.window_contexts
            .get(&id)
            .map(|host| host.surface.window())
    }

    pub(super) fn geometry_of(&self, id: WindowId) -> WindowGeometry {
        self.window_contexts
            .get(&id)
            .map(|host| host.geometry)
            .unwrap_or_default()
    }

    pub(super) fn content_zoom_of(&self, id: WindowId) -> f32 {
        self.window_contexts
            .get(&id)
            .map_or(1.0, |host| host.content_zoom)
    }

    pub(super) fn content_geometry_of(&self, id: WindowId) -> WindowGeometry {
        self.geometry_of(id).content(self.content_zoom_of(id))
    }

    pub(super) fn effective_minimum_size_of(&self, id: WindowId) -> (f64, f64) {
        self.window_contexts.get(&id).map_or((1.0, 1.0), |host| {
            nana_ui_platform::effective_minimum_size(
                host.settings.minimum_size,
                host.settings.min_content_size,
                host.content_zoom,
            )
        })
    }

    /// Map a global logical screen point into `id`'s content logical
    /// coordinates using the live window's client screen origin and content zoom.
    pub(super) fn screen_to_content_point(
        &self,
        id: WindowId,
        screen_position: [f32; 2],
    ) -> Option<[f32; 2]> {
        if !screen_position[0].is_finite() || !screen_position[1].is_finite() {
            return None;
        }
        let window = self.window(id)?;
        let zoom = self.content_zoom_of(id);
        let origin = window_screen_origin(window.as_ref(), zoom)?;
        let ratio = origin.client_ratio.max(1e-4);
        let x = (screen_position[0] - origin.origin.0) / ratio;
        let y = (screen_position[1] - origin.origin.1) / ratio;
        let size = self.content_geometry_of(id).logical_size;
        (x >= 0.0 && y >= 0.0 && x <= size.0 && y <= size.1).then_some([x, y])
    }

    pub(super) fn output_geometry_of(&self, id: WindowId) -> WindowGeometry {
        self.window_contexts
            .get(&id)
            .map(|host| schedule::output_geometry(host.geometry, host.drawable_geometry))
            .unwrap_or_default()
            .content(self.content_zoom_of(id))
    }

    pub(super) fn presentation_of(&self, id: WindowId) -> ResolvedWindowPresentation {
        self.window_contexts
            .get(&id)
            .map_or_else(ResolvedWindowPresentation::closed, |host| {
                host.presentation.clone()
            })
    }

    pub(super) fn material_of(&self, id: WindowId) -> MaterialOutcome {
        self.presentation_of(id).effective()
    }

    pub(super) fn composition_work_of(&self, id: WindowId) -> CompositionWork {
        #[allow(unused_mut)]
        let mut work = CompositionWork {
            native_content: self
                .native_content
                .get(&id)
                .map(NativeContentMirror::work)
                .unwrap_or_default(),
            commits: 0,
            tree_mutations: 0,
            native_chrome_writes: self.native_chrome_writes.get(),
        };
        #[cfg(target_os = "windows")]
        if let Some(composition) = self
            .window_contexts
            .get(&id)
            .and_then(|host| host.surface.windows_composition())
        {
            let composed = composition.work();
            work.commits = composed.commits;
            work.tree_mutations = composed.tree_mutations;
        }
        // Core Animation publishes edits with the run loop; there is no commit
        // of the host's to count.
        #[cfg(target_os = "macos")]
        if let Some(layers) = self.native_layers.get(&id) {
            work.tree_mutations = layers.mutations();
        }
        work
    }

    pub(super) fn window_min_present_interval(&self, id: WindowId) -> Option<Duration> {
        let host = self.window_contexts.get(&id)?;
        crate::scene_host::schedule::min_present_interval(
            host.surface.present_mode(),
            host.refresh_rate_millihertz,
            self.program.max_frame_rate(id),
        )
    }

    pub(super) fn request_redraw(&mut self, id: WindowId) {
        if !self.window_contexts.contains_key(&id) {
            return;
        }
        let min_interval = self.window_min_present_interval(id);
        let now = Instant::now();
        let schedule = self.frame_schedules.entry(id).or_default();
        if schedule.request_redraw(min_interval, now).is_some() {
            return;
        }
        if let Some(host) = self.window_contexts.get(&id) {
            host.surface.window().request_redraw();
        }
    }

    pub(super) fn request_redraw_urgent(&mut self, id: WindowId) {
        if let Some(schedule) = self.frame_schedules.get_mut(&id) {
            schedule.clear_pending_redraw();
        }
        if let Some(host) = self.window_contexts.get(&id) {
            host.surface.window().request_redraw();
        }
    }

    #[cfg(target_os = "windows")]
    pub(super) fn resize_sync_interval(&self, id: WindowId) -> Option<Duration> {
        let host = self.window_contexts.get(&id)?;
        let refresh = host.refresh_rate_millihertz;
        let cap = self.program.max_frame_rate(id);
        self.window_min_present_interval(id).or_else(|| {
            crate::scene_host::schedule::min_present_interval(
                nana_ui_renderer::SurfacePresentMode::Mailbox,
                refresh,
                cap,
            )
        })
    }

    #[cfg(target_os = "windows")]
    pub(super) fn redraw_if_due(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        if !self.can_present(id) || self.startup_holds(id) || self.render_suspended {
            self.request_redraw_urgent(id);
            return;
        }
        let interval = self.resize_sync_interval(id);
        let now = Instant::now();
        if self
            .frame_schedules
            .entry(id)
            .or_default()
            .request_redraw(interval, now)
            .is_some()
        {
            if let Some(window) = self.window(id) {
                nana_window::validate_client_area(window.as_ref());
            }
            return;
        }
        self.redraw(event_loop, id);
    }

    pub(super) fn request_redraw_all(&mut self) {
        for id in self.known_window_ids() {
            self.request_redraw(id);
        }
    }

    pub(super) fn record_presentation_work(
        &mut self,
        id: WindowId,
        output_work: OutputWorkObservation,
        gpu_work: Option<GpuWorkObservation>,
    ) {
        let mut work = PresentationWork::default();
        work.record_output_work(output_work);
        if let Some(gpu_work) = gpu_work {
            work.record_gpu_work(gpu_work);
        }
        self.last_presentation_work.insert(id, work);
        self.program.write_document(id, |document| {
            let context = document.context_mut();
            context.record_output_work(output_work);
            context.record_presentation_gpu_work(gpu_work);
        });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Host-owned resources form one callback context"
)]
pub(super) fn program_context<Message: Send + 'static>(
    dispatch: Arc<dyn Fn(WindowId, Message) + Send + Sync>,
    graphics: &crate::HostedGpuShared,
    id: WindowId,
    geometry: WindowGeometry,
    tasks: TaskPool<Message>,
    presentation: ResolvedWindowPresentation,
    composition_work: CompositionWork,
    appearance: Option<nana_ui_platform::SystemAppearance>,
    startup: &nana_ui_renderer::StartupHandle,
) -> RuntimeProgramContext<Message> {
    let context = new_program_context(
        id,
        geometry,
        graphics.gpu().clone(),
        presentation,
        composition_work,
        dispatch,
        tasks,
        appearance,
        startup.clone(),
    );
    let context = program_context_with_gpu_adapters(context, graphics.adapter_selection());
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let context = with_surface_instance(context, graphics.wgpu_instance().clone());
    context
}

pub(super) fn accessibility_snapshot<Program: RuntimeProgram>(
    program: &mut Program,
    id: WindowId,
) -> Vec<nana_ui_runtime::AccessibilityNode> {
    program
        .read_document(id, |document| {
            document
                .context()
                .world()
                .project_accessibility(document.document())
        })
        .unwrap_or_default()
}

#[cfg(not(target_os = "android"))]
pub(super) fn accessibility_world_generation<Program: RuntimeProgram>(
    program: &mut Program,
    id: WindowId,
) -> Option<u64> {
    program.read_document(id, |document| document.context().world().generation())
}

#[cfg(not(target_os = "android"))]
pub(super) fn next_accessibility_update(
    flush: Option<AccessibilityUpdate>,
    program: Option<AccessibilityUpdate>,
    scale_factor_changed: bool,
    projector_generation: Option<u64>,
    world_generation: Option<u64>,
    snapshot: impl FnOnce() -> Vec<nana_ui_runtime::AccessibilityNode>,
) -> Option<AccessibilityUpdate> {
    if scale_factor_changed {
        return Some(AccessibilityUpdate::Full {
            generation: world_generation,
            nodes: snapshot(),
        });
    }
    if flush.is_some() && program.is_some() {
        return Some(AccessibilityUpdate::Full {
            generation: world_generation,
            nodes: snapshot(),
        });
    }
    if let Some(update) = flush.or(program) {
        let queued = match &update {
            AccessibilityUpdate::Full { generation, .. } => *generation,
            AccessibilityUpdate::Delta(delta) => Some(delta.generation),
        };
        if (projector_generation.is_none() && matches!(&update, AccessibilityUpdate::Delta(_)))
            || world_generation.is_some_and(|world| queued.is_some_and(|queued| queued < world))
        {
            return Some(AccessibilityUpdate::Full {
                generation: world_generation,
                nodes: snapshot(),
            });
        }
        return Some(update);
    }
    if projector_generation.is_some() && projector_generation == world_generation {
        return None;
    }
    Some(AccessibilityUpdate::Full {
        generation: world_generation,
        nodes: snapshot(),
    })
}

pub(super) fn drag_scene_window(drag: &dyn winit::window::Window) -> Result<(), WindowError> {
    if covers_display(drag) {
        return Err(WindowError::OperationFailed(
            "cannot drag fullscreen window".into(),
        ));
    }
    if nana_window::drag_custom_title_bar(drag) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Err(WindowError::OperationFailed(
            "custom title-bar drag did not handle window move".into(),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        drag.drag_window()
            .map_err(super::windows::window_request_error)
    }
}

pub(super) fn resize_scene_window(window: &dyn winit::window::Window, edge: WindowResizeEdge) {
    if covers_display(window) {
        return;
    }
    if resize_custom_frame(window, frame_resize_edge(edge)) {
        return;
    }
    let _ = window.drag_resize_window(match edge {
        WindowResizeEdge::North => winit::window::ResizeDirection::North,
        WindowResizeEdge::South => winit::window::ResizeDirection::South,
        WindowResizeEdge::East => winit::window::ResizeDirection::East,
        WindowResizeEdge::West => winit::window::ResizeDirection::West,
        WindowResizeEdge::NorthEast => winit::window::ResizeDirection::NorthEast,
        WindowResizeEdge::NorthWest => winit::window::ResizeDirection::NorthWest,
        WindowResizeEdge::SouthEast => winit::window::ResizeDirection::SouthEast,
        WindowResizeEdge::SouthWest => winit::window::ResizeDirection::SouthWest,
    });
}

pub(super) fn frame_resize_edge(edge: WindowResizeEdge) -> FrameResizeEdge {
    match edge {
        WindowResizeEdge::North => FrameResizeEdge::North,
        WindowResizeEdge::South => FrameResizeEdge::South,
        WindowResizeEdge::East => FrameResizeEdge::East,
        WindowResizeEdge::West => FrameResizeEdge::West,
        WindowResizeEdge::NorthEast => FrameResizeEdge::NorthEast,
        WindowResizeEdge::NorthWest => FrameResizeEdge::NorthWest,
        WindowResizeEdge::SouthEast => FrameResizeEdge::SouthEast,
        WindowResizeEdge::SouthWest => FrameResizeEdge::SouthWest,
    }
}

pub(super) fn frame_resize_edge_for(
    settings: &WindowDescriptor,
    geometry: &WindowGeometry,
    fullscreen: bool,
    x: f32,
    y: f32,
) -> Option<WindowResizeEdge> {
    if settings.system_caption
        || !settings.resizable
        || !settings.auto_resize_border
        || geometry.maximized
        || fullscreen
    {
        return None;
    }
    window_resize_edge(geometry.logical_size, x, y, RESIZE_HANDLE_SIZE)
}

pub(super) fn window_cursor_override(
    cursor: &WindowCursor,
) -> (Option<super::host_services::NativeCursor>, Option<bool>) {
    use super::host_services::NativeCursor;
    match cursor {
        WindowCursor::Automatic => (None, None),
        WindowCursor::Default => (Some(NativeCursor::System(CursorIcon::Default)), None),
        WindowCursor::Pointer => (Some(NativeCursor::System(CursorIcon::Pointer)), None),
        WindowCursor::Text => (Some(NativeCursor::System(CursorIcon::Text)), None),
        WindowCursor::Move => (Some(NativeCursor::System(CursorIcon::Move)), None),
        WindowCursor::Grab => (Some(NativeCursor::System(CursorIcon::Grab)), None),
        WindowCursor::Grabbing => (Some(NativeCursor::System(CursorIcon::Grabbing)), None),
        WindowCursor::NotAllowed => (Some(NativeCursor::System(CursorIcon::NotAllowed)), None),
        WindowCursor::Crosshair => (Some(NativeCursor::System(CursorIcon::Crosshair)), None),
        WindowCursor::Help => (Some(NativeCursor::System(CursorIcon::Help)), None),
        WindowCursor::Wait => (Some(NativeCursor::System(CursorIcon::Wait)), None),
        WindowCursor::Progress => (Some(NativeCursor::System(CursorIcon::Progress)), None),
        WindowCursor::ZoomIn => (Some(NativeCursor::System(CursorIcon::ZoomIn)), None),
        WindowCursor::ZoomOut => (Some(NativeCursor::System(CursorIcon::ZoomOut)), None),
        WindowCursor::None => (Some(NativeCursor::System(CursorIcon::Default)), Some(false)),
        WindowCursor::Custom(spec) => {
            if spec.fallback() == nana_ui_core::SystemCursor::None && !spec.is_valid() {
                (Some(NativeCursor::System(CursorIcon::Default)), Some(false))
            } else {
                (Some(NativeCursor::Custom(spec.clone())), None)
            }
        }
    }
}

pub(super) fn frame_edge_cursor(edge: WindowResizeEdge) -> CursorIcon {
    match edge {
        WindowResizeEdge::East | WindowResizeEdge::West => CursorIcon::EwResize,
        WindowResizeEdge::North | WindowResizeEdge::South => CursorIcon::NsResize,
        WindowResizeEdge::NorthEast | WindowResizeEdge::SouthWest => CursorIcon::NeswResize,
        WindowResizeEdge::NorthWest | WindowResizeEdge::SouthEast => CursorIcon::NwseResize,
    }
}

pub(super) fn scene_paint_viewport(
    geometry: &WindowGeometry,
    material: MaterialOutcome,
    theme: &nana_ui_core::CompiledTheme,
    window_background: Option<nana_ui_core::SemanticColor>,
) -> ScenePaintViewport {
    ScenePaintViewport {
        logical_size: [geometry.logical_size.0, geometry.logical_size.1],
        physical_size: [geometry.physical_size.0, geometry.physical_size.1],
        scale_factor: geometry.scale_factor,
        scene_origin: [0.0, 0.0],
        target_origin: [0.0, 0.0],
        clear_color: scene_clear_color_for_theme(theme, material, window_background),
        clear: true,
    }
}

fn scene_clear_color_for_theme(
    theme: &nana_ui_core::CompiledTheme,
    material: MaterialOutcome,
    window_background: Option<nana_ui_core::SemanticColor>,
) -> [f32; 4] {
    if material.wants_transparent_surface() {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let color = window_background.unwrap_or(theme.style_model().palette.background);
    pack_linear([color.r, color.g, color.b, color.a])
}

#[cfg(test)]
pub(super) fn scene_clear_color(
    theme: ThemeAppearance,
    material: MaterialOutcome,
    window_background: Option<nana_ui_core::SemanticColor>,
) -> [f32; 4] {
    if material.wants_transparent_surface() {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let color = window_background.unwrap_or_else(|| theme.palette().background);
    pack_linear([color.r, color.g, color.b, color.a])
}

pub(super) fn allows_modal_parent_event(event: &WinitWindowEvent) -> bool {
    matches!(
        event,
        WinitWindowEvent::RedrawRequested
            | WinitWindowEvent::SurfaceResized(_)
            | WinitWindowEvent::Moved(_)
            | WinitWindowEvent::ScaleFactorChanged { .. }
            | WinitWindowEvent::Occluded(_)
            | WinitWindowEvent::Destroyed
            | WinitWindowEvent::Focused(false)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForwardPointerAction {
    Dispatch,
    RestorePassthrough,
    IgnoreUntilRecovered,
}

pub(super) fn forward_pointer_event(event: &WinitWindowEvent) -> bool {
    matches!(
        event,
        WinitWindowEvent::PointerMoved { .. }
            | WinitWindowEvent::PointerEntered { .. }
            | WinitWindowEvent::PointerLeft { .. }
            | WinitWindowEvent::PointerButton { .. }
    )
}

pub(super) fn forward_pointer_action(
    forwards: bool,
    os_passthrough: bool,
    hits_content: bool,
    gesture_active: bool,
    event: &WinitWindowEvent,
) -> ForwardPointerAction {
    if !forward_pointer_event(event) {
        return ForwardPointerAction::Dispatch;
    }
    if os_passthrough {
        return ForwardPointerAction::IgnoreUntilRecovered;
    }
    if !forwards {
        return ForwardPointerAction::Dispatch;
    }
    if gesture_active {
        return ForwardPointerAction::Dispatch;
    }
    match event {
        WinitWindowEvent::PointerLeft { .. } => ForwardPointerAction::RestorePassthrough,
        WinitWindowEvent::PointerMoved { .. }
        | WinitWindowEvent::PointerEntered { .. }
        | WinitWindowEvent::PointerButton { .. } => {
            if hits_content {
                ForwardPointerAction::Dispatch
            } else {
                ForwardPointerAction::RestorePassthrough
            }
        }
        _ => ForwardPointerAction::Dispatch,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RoutedWindowCommand {
    SetMousePassthrough(WindowId, MousePassthroughMode),
    SetSkipTaskbar(WindowId, bool),
    Open(WindowId),
    Focus(WindowId),
    Close(WindowId),
    SetTitle(WindowId),
    Move(WindowId),
    SetBounds(WindowId),
    SetFullscreen(WindowId),
    SetMinimized(WindowId),
    SetMaximized(WindowId),
    SetAlwaysOnTop(WindowId),
    SetContentAspectRatio(WindowId),
    SetNativeWindowControlsVisible(WindowId),
    SetIcon(WindowId),
    SetMenuBar(WindowId),
    OpenFileDialog(WindowId),
    SetApplicationIcon,
    Drag(WindowId),
    TakeHeldDrag(WindowId),
    SetShadow(WindowId),
    SetContentZoom(WindowId),
    SetSizeLimits(WindowId),
    SetMinContentSize(WindowId),
    SetRememberedBounds(WindowId),
    SetPopupAnchor(WindowId),
    Ignore,
}

pub(super) fn route_window_command(
    command: &WindowCommand,
    known: &[WindowId],
) -> RoutedWindowCommand {
    let known = |id: WindowId| known.contains(&id);
    match command {
        WindowCommand::SetMousePassthrough { id, enabled } => {
            RoutedWindowCommand::SetMousePassthrough(
                *id,
                MousePassthroughMode::passthrough(*enabled),
            )
        }
        WindowCommand::SetMousePassthroughForward { id, enabled } => {
            RoutedWindowCommand::SetMousePassthrough(*id, MousePassthroughMode::forward(*enabled))
        }
        WindowCommand::SetSkipTaskbar { id, skip_taskbar } => {
            RoutedWindowCommand::SetSkipTaskbar(*id, *skip_taskbar)
        }
        WindowCommand::Open { id, .. } if known(*id) => RoutedWindowCommand::Focus(*id),
        WindowCommand::Open { id, .. } => RoutedWindowCommand::Open(*id),
        WindowCommand::Close(id) if !known(*id) => RoutedWindowCommand::Ignore,
        WindowCommand::Close(id) => RoutedWindowCommand::Close(*id),
        WindowCommand::Focus(id) if known(*id) => RoutedWindowCommand::Focus(*id),
        WindowCommand::SetTitle { id, .. } if known(*id) => RoutedWindowCommand::SetTitle(*id),
        WindowCommand::Move { id, .. } if known(*id) => RoutedWindowCommand::Move(*id),
        WindowCommand::SetBounds { id, .. } if known(*id) => RoutedWindowCommand::SetBounds(*id),
        WindowCommand::SetFullscreen { id, .. } if known(*id) => {
            RoutedWindowCommand::SetFullscreen(*id)
        }
        WindowCommand::SetMinimized { id, .. } if known(*id) => {
            RoutedWindowCommand::SetMinimized(*id)
        }
        WindowCommand::SetMaximized { id, .. } if known(*id) => {
            RoutedWindowCommand::SetMaximized(*id)
        }
        WindowCommand::SetAlwaysOnTop { id, .. } if known(*id) => {
            RoutedWindowCommand::SetAlwaysOnTop(*id)
        }
        WindowCommand::SetContentAspectRatio { id, .. } if known(*id) => {
            RoutedWindowCommand::SetContentAspectRatio(*id)
        }
        WindowCommand::SetNativeWindowControlsVisible { id, .. } if known(*id) => {
            RoutedWindowCommand::SetNativeWindowControlsVisible(*id)
        }
        WindowCommand::SetIcon { id, .. } if known(*id) => RoutedWindowCommand::SetIcon(*id),
        WindowCommand::SetMenuBar { id, .. } if known(*id) => RoutedWindowCommand::SetMenuBar(*id),
        WindowCommand::OpenFileDialog { id, .. } => RoutedWindowCommand::OpenFileDialog(*id),
        WindowCommand::SetApplicationIcon { .. } => RoutedWindowCommand::SetApplicationIcon,
        WindowCommand::Drag(id) if known(*id) => RoutedWindowCommand::Drag(*id),
        WindowCommand::TakeHeldDrag { id, .. } if known(*id) => {
            RoutedWindowCommand::TakeHeldDrag(*id)
        }
        WindowCommand::SetShadow { id, .. } if known(*id) => RoutedWindowCommand::SetShadow(*id),
        WindowCommand::SetContentZoom { id, .. } if known(*id) => {
            RoutedWindowCommand::SetContentZoom(*id)
        }
        WindowCommand::SetSizeLimits { id, .. } if known(*id) => {
            RoutedWindowCommand::SetSizeLimits(*id)
        }
        WindowCommand::SetMinContentSize { id, .. } if known(*id) => {
            RoutedWindowCommand::SetMinContentSize(*id)
        }
        WindowCommand::SetRememberedBounds { id, .. } if known(*id) => {
            RoutedWindowCommand::SetRememberedBounds(*id)
        }
        WindowCommand::SetPopupAnchor { id, .. } if known(*id) => {
            RoutedWindowCommand::SetPopupAnchor(*id)
        }
        _ => RoutedWindowCommand::Ignore,
    }
}

pub(super) fn windows_to_redraw(redraw: RuntimeRedraw, known: &[WindowId]) -> Vec<WindowId> {
    match redraw {
        RuntimeRedraw::None => Vec::new(),
        RuntimeRedraw::Window(id) => known.iter().copied().filter(|known| *known == id).collect(),
        RuntimeRedraw::All => known.to_vec(),
        RuntimeRedraw::Windows(ids) => known
            .iter()
            .copied()
            .filter(|id| ids.contains(id))
            .collect(),
    }
}

pub(super) fn invalidate_program_host_textures(
    window_ids: impl IntoIterator<Item = WindowId>,
    mut host_textures: impl FnMut(WindowId) -> Option<HostTextureRegistry>,
) -> usize {
    let mut invalidated = 0;
    for id in window_ids {
        if let Some(registry) = host_textures(id) {
            invalidated += registry.invalidate_all();
        }
    }
    invalidated
}

pub(super) fn scene_runtime_input_update(
    disposition: nana_ui_platform::InputDisposition,
    id: WindowId,
    program_input: Result<RuntimeProgramUpdate, FrameworkError>,
) -> RuntimeProgramUpdate {
    let program_update = program_input.unwrap_or_default();
    if disposition.prevent_default {
        RuntimeProgramUpdate::redraw(id).merge(program_update)
    } else {
        program_update
    }
}

pub(super) fn window_screen_origin(
    window: &dyn winit::window::Window,
    content_zoom: f32,
) -> Option<ScreenSpace> {
    window_screen_origin_with_reference_scale(window, content_zoom, window_reference_scale(window))
}

pub(super) fn window_screen_origin_with_reference_scale(
    window: &dyn winit::window::Window,
    content_zoom: f32,
    reference_scale: Option<f64>,
) -> Option<ScreenSpace> {
    let own = window.scale_factor().max(0.01);
    let scale = desktop_scale(own, reference_scale);
    window.outer_position().ok().map(|outer| {
        let surface = window.surface_position();
        let position = winit::dpi::PhysicalPosition::new(outer.x + surface.x, outer.y + surface.y);
        let origin = position.to_logical::<f32>(scale);
        ScreenSpace {
            origin: (origin.x, origin.y),
            client_ratio: (own / scale) as f32 * content_zoom,
        }
    })
}

pub(super) fn normalized_scale_factor(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}
