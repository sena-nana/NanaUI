//! Compositor layer promotion, demotion, and node lifecycle tracking.

use super::*;
use crate::scene;

impl UiScene {
    /// The boxes that fade their scroll edges and, as presented now, do
    /// nothing else, among the ones a presentation can change that of: those
    /// a motion composes as a group, those a layer presents, and those
    /// presented while a layer is pending. They are the ones whose groups
    /// the visibility index culls through
    /// ([`OpacityGroup::is_edge_fade_only`]).
    fn faded_groups_culled_through(&self) -> Vec<StableNodeId> {
        let mut culled: Vec<StableNodeId> = self
            .nodes
            .opacity_motion
            .iter()
            .chain(&self.nodes.filter_motion)
            .chain(self.compositor.layers.keys())
            .chain(self.compositor.pending.keys())
            .copied()
            .filter(|id| {
                self.nodes
                    .get(id)
                    .is_some_and(|node| scene::groups::has_scroll_edge_fade(node))
                    && self
                        .own_opacity_group(*id)
                        .is_some_and(|group| group.is_edge_fade_only())
            })
            .collect();
        culled.sort_unstable();
        culled.dedup();
        culled
    }

    /// Bind compositor overlays from B's presentation store. Does not rebuild
    /// primitives on motion timestamp advance.
    ///
    /// A layer that moves does move the retained visibility index, though, and
    /// that is re-derived here: no extraction reaches this path, so nothing
    /// else will.
    pub fn apply_presentation(
        &mut self,
        store: &PresentationStore,
        now: Duration,
        descriptors: Option<&MotionDescriptorStore>,
    ) {
        let culled_before = self.faded_groups_culled_through();
        let before = self.compositor.gpu.now;
        let rebound = if let Some(store) = descriptors {
            self.compositor.sync_gpu_pack(store, now)
        } else {
            self.compositor.gpu.now = now;
            false
        };
        // Glyph and chart presentation is live only while the clock is short
        // of its end, and the frame that reaches the end is the one that
        // shows it finished. Nothing else of the scene changes on that frame,
        // so without a new epoch the painter would keep the frame before it:
        // the last glyph part-way through its fade, or, with no intro to
        // play, not yet shown at all.
        let ended = |until: Duration| before < until && until <= now;
        let rewound_live = now < before
            && (self
                .glyph_live
                .values()
                .any(|until| until.is_none_or(|until| until > now))
                || self.gpu_payload_live.values().any(|until| *until > now));
        if rewound_live
            || self
                .glyph_live
                .values()
                .any(|until| until.is_some_and(ended))
            || self.gpu_payload_live.values().any(|until| ended(*until))
        {
            self.presentation_changed(scene::change::ChangeSet::EMPTY);
        }
        self.compositor.last_promoted = 0;
        self.compositor.last_demoted = 0;
        let mut candidates = self.compositor.requested.clone();
        for overlay in store.overlays() {
            if overlay.track.property.animation_class() != AnimationClass::Compositor {
                continue;
            }
            if let Some(node) = StableNodeId::new(overlay.track.target.get())
                && self.nodes.contains_key(&node)
            {
                candidates.insert(node);
            }
        }
        for node in self.compositor.layers.keys().copied() {
            candidates.insert(node);
        }
        for node in self.compositor.phases.keys().copied() {
            candidates.insert(node);
        }
        // Motion inside a subtree that generates no box (`hidden`,
        // `display: none`, a closed overlay branch) shows nothing at any later
        // clock, so it drives no frames, as a CSS animation under
        // `display: none` does not run. Showing the subtree extracts it again
        // and the motion drives frames from there.
        let shown = |node: &StableNodeId| {
            self.nodes
                .get(node)
                .filter(|meta| meta.flags.contains(scene::NodeMetaFlags::BOX_VISIBLE))
        };
        let motion_live_before = self.compositor.motion_live;
        self.compositor.motion_live = store.overlays().any(|overlay| {
            overlay.track.property.animation_class() == AnimationClass::Compositor
                && StableNodeId::new(overlay.track.target.get())
                    .is_some_and(|node| shown(&node).is_some())
                && track_changes_after(&overlay.track, now)
        }) || descriptors.is_some_and(|descriptors| {
            candidates.iter().any(|node| {
                shown(node).is_some_and(|meta| {
                    meta.compositor_meta().is_some_and(|c| {
                        c.bindings.iter().any(|track| {
                            store.get(*track).is_none()
                                && descriptors.handle_for(*track).is_some_and(|handle| {
                                    descriptors.get(handle).is_some_and(|desc| {
                                        desc.playback.play_state != AnimationPlayState::Paused
                                            && descriptors.evaluate(handle, now).is_some_and(
                                                |sample| {
                                                    sample_changes_after(
                                                        &sample,
                                                        desc.curve,
                                                        desc.playback,
                                                    )
                                                },
                                            )
                                    })
                                })
                        })
                    })
                })
            })
        });

        if candidates.is_empty()
            && self.nodes.opacity_motion.is_empty()
            && self.nodes.filter_motion.is_empty()
        {
            if motion_live_before != self.compositor.motion_live {
                self.presentation_restarted(scene::change::ChangeSet::EMPTY);
            }
            self.present_inline_objects(now);
            self.compositor.last_store_revision = Some(store.compositor_revision());
            return;
        }

        let surface_generation = self.compositor.surface_generation;
        // A slot bound under the same track and generation that holds
        // another descriptor changes what is presented like any other
        // change of a layer: the tables that name the slots are dropped
        // below, and the change is published to whoever painted from it.
        let mut changed = motion_live_before != self.compositor.motion_live || rebound;
        let mut needs_bounds_refresh = false;
        let mut opacity_groups = NodeSet::default();
        let mut filter_groups = NodeSet::default();
        let extended_before = self.compositor.presents_extended_filter();

        for node in candidates {
            let Some(extracted) = self.nodes.get(&node) else {
                self.compositor.phases.remove(&node);
                if self.compositor.pending.remove(&node).is_some() {
                    changed = true;
                    needs_bounds_refresh = true;
                }
                if self.compositor.layers.remove(&node).is_some() {
                    self.compositor.last_demoted = self.compositor.last_demoted.saturating_add(1);
                    changed = true;
                }
                continue;
            };
            // The one read of the projection tables in this loop, and it
            // reads only where the node's box stands: a column made from the
            // records and from which placements are live. The loop writes
            // compositor state alone, so that column is current here though
            // the columns made from layers and motion are behind until the
            // drop below. A read of any other column from inside this loop
            // would see the frame before.
            let snapshot = layer_snapshot(
                extracted,
                self.placed_layout(extracted),
                store,
                now,
                self.presentation_frame_interval,
                descriptors,
            );
            if snapshot.has_opacity
                && (scene::has_extracted_child(&self.nodes, extracted)
                    || extracted.has_custom_paint()
                    || extracted
                        .flags
                        .contains(scene::NodeMetaFlags::HAS_WIDGET_PAINT)
                    || self.node_primitive_count(node) > 1)
            {
                opacity_groups.insert(node);
            }
            // A presented filter always isolates its node, a leaf included:
            // the quad's own filter is baked at extraction, and the sample
            // reaches paint only as the group's uniform.
            if snapshot.effect.is_some() || snapshot.motion_streak.is_some() {
                filter_groups.insert(node);
            }
            let eligible = snapshot.eligible || self.compositor.requested.contains(&node);
            let previous = self.compositor.phases.get(&node).cloned();
            let waiting = eligible
                && match previous {
                    None => !hold_elapsed(
                        now,
                        snapshot.eligible_since.unwrap_or(now),
                        LAYER_PROMOTE_HOLD,
                    ),
                    Some(LayerPhase::PendingPromote { since }) => {
                        !hold_elapsed(now, since, LAYER_PROMOTE_HOLD)
                    }
                    _ => false,
                };
            if waiting {
                let old = self.compositor.pending.get(&node);
                changed |= old != Some(&snapshot);
                needs_bounds_refresh |= old.is_none_or(|old| {
                    old.transform != snapshot.transform || old.clip != snapshot.clip
                });
                self.compositor.pending.insert(node, snapshot.clone());
            } else if self.compositor.pending.remove(&node).is_some() {
                changed = true;
                needs_bounds_refresh = true;
            }
            // Demotion retains allocation, not a removed track's last sample.
            // Cancelling an opacity track must immediately restore base paint,
            // including while another property keeps this layer alive.
            let gpu_clip_id = self.gpu_clip_motion_id(node);
            if let Some(layer) = self.compositor.layers.get_mut(&node) {
                let bindings_changed = layer.bindings != snapshot.bindings;
                let clip_gpu_active = gpu_clip_id != 0
                    && !bindings_changed
                    && layer.clip.is_some() == snapshot.clip.is_some();
                let clip_cpu_changed = !clip_gpu_active && layer.clip != snapshot.clip;
                let projection_changed = layer.transform != snapshot.transform
                    || layer.kind != snapshot.kind
                    || layer.z_index != extracted.z_index
                    || clip_cpu_changed;
                // A filter sample, like an opacity sample, changes the
                // group's uniform: no geometry, layout or extraction.
                changed |= projection_changed
                    || layer.opacity != snapshot.opacity
                    || layer.effect != snapshot.effect
                    || layer.motion_streak != snapshot.motion_streak
                    || bindings_changed;
                needs_bounds_refresh |= projection_changed || bindings_changed;
                layer.transform = snapshot.transform;
                layer.opacity = snapshot.opacity;
                layer.clip = snapshot.clip;
                layer.kind = snapshot.kind;
                layer.bindings.clone_from(&snapshot.bindings);
                layer.effect = snapshot.effect;
                layer.motion_streak = snapshot.motion_streak;
                layer.z_index = extracted.z_index;
            }
            match (eligible, previous) {
                (true, None) => {
                    let since = snapshot.eligible_since.unwrap_or(now);
                    if hold_elapsed(now, since, LAYER_PROMOTE_HOLD) {
                        let z_index = extracted.z_index;
                        self.compositor.layers.insert(
                            node,
                            make_layer(extracted.id, z_index, snapshot, surface_generation),
                        );
                        self.compositor.phases.insert(node, LayerPhase::Active);
                        self.compositor.last_promoted =
                            self.compositor.last_promoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    } else {
                        self.compositor
                            .phases
                            .insert(node, LayerPhase::PendingPromote { since });
                    }
                }
                (true, Some(LayerPhase::PendingPromote { since })) => {
                    if hold_elapsed(now, since, LAYER_PROMOTE_HOLD) {
                        let z_index = extracted.z_index;
                        self.compositor.layers.insert(
                            node,
                            make_layer(extracted.id, z_index, snapshot, surface_generation),
                        );
                        self.compositor.phases.insert(node, LayerPhase::Active);
                        self.compositor.last_promoted =
                            self.compositor.last_promoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    } else {
                        self.compositor
                            .phases
                            .insert(node, LayerPhase::PendingPromote { since });
                    }
                }
                (true, Some(LayerPhase::Active) | Some(LayerPhase::PendingDemote { .. })) => {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        self.compositor.layers.entry(node)
                    {
                        let z_index = extracted.z_index;
                        entry.insert(make_layer(
                            extracted.id,
                            z_index,
                            snapshot,
                            surface_generation,
                        ));
                        self.compositor.last_promoted =
                            self.compositor.last_promoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    }
                    self.compositor.phases.insert(node, LayerPhase::Active);
                }
                (false, Some(LayerPhase::Active)) => {
                    self.compositor
                        .phases
                        .insert(node, LayerPhase::PendingDemote { since: now });
                }
                (false, Some(LayerPhase::PendingDemote { since })) => {
                    if hold_elapsed(now, since, LAYER_DEMOTE_HOLD) {
                        self.compositor.layers.remove(&node);
                        self.compositor.phases.remove(&node);
                        self.compositor.last_demoted =
                            self.compositor.last_demoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    }
                }
                (false, Some(LayerPhase::PendingPromote { .. }) | None) => {
                    self.compositor.phases.remove(&node);
                }
            }
        }

        // Only a change of isolation membership rebuilds retained projection.
        // Sampling opacity (including pending promotion and terminal holds)
        // changes group uniforms, not geometry, layout, or Runtime extraction.
        let changed_groups: Vec<_> = self
            .nodes
            .opacity_motion
            .symmetric_difference(&opacity_groups)
            .chain(
                self.nodes
                    .filter_motion
                    .symmetric_difference(&filter_groups),
            )
            .copied()
            .collect();
        let mut carried = self.take_derived().unwrap_or_default();
        #[cfg(any(test, feature = "test-counters"))]
        let entered = scene::derived_counts::Entered::of(
            scene::derived_counts::Pass::Presentation,
            &carried,
            self.change_revision(),
        );
        let groups_changed = !changed_groups.is_empty();
        if groups_changed {
            self.nodes.opacity_motion = opacity_groups;
            self.nodes.filter_motion = filter_groups;
            let mut rebuild = NodeSet::default();
            let mut pending = changed_groups;
            while let Some(id) = pending.pop() {
                if rebuild.insert(id)
                    && let Some(node) = self.nodes.get(&id)
                {
                    pending.extend(node.children.iter().copied());
                }
            }
            self.rebuild_scratch.begin();
            let mut changes = scene::DeltaChanges::default();
            for id in rebuild {
                self.reproject_node_primitives(id, &mut changes);
            }
            self.rebuild_scratch.end();
            self.sort_primitives();
            carried.frame_plan = None;
            changed = true;
        }
        // After the rebuild, which builds an inline object where the text
        // lays it out: presented before, an object under a group that forms
        // or dissolves this frame would show there, unpresented, until the
        // next one.
        self.present_inline_objects(now);

        debug_assert!(
            changed || !needs_bounds_refresh,
            "bounds are refreshed for a layer that moved, and the tables that place it are kept"
        );
        if changed {
            self.presented_projection_changed(&mut carried);
        }
        if extended_before != self.compositor.presents_extended_filter() {
            carried.extended_color = None;
        }
        if groups_changed {
            if carried.visibility.take().is_some() {
                if let Ok(plan) = self.compile_frame_plan() {
                    let ext = carried.extended_color;
                    self.store_derived(scene::derived::SceneDerived {
                        projection: None,
                        retired_projection: carried.retired_projection,
                        stale_rows: carried.stale_rows,
                        frame_plan: Some(Arc::clone(&plan)),
                        visibility: None,
                        extended_color: ext,
                    });
                    let _ = self.derived_projection();
                    let vis = Arc::new(scene::VisibilityIndex::new(self, plan));
                    self.set_derived_visibility(vis);
                } else {
                    self.store_derived(carried);
                }
            } else {
                self.store_derived(carried);
            }
        } else if needs_bounds_refresh
            || (self.compositor_projection_dirty && self.compositor.has_presentation())
            // What a group that fades its scroll edges holds is culled only
            // while the fade is all the group does. A sample can end that,
            // or bring it back, with the same groups as before: the bounds
            // are the index's to say again.
            || culled_before != self.faded_groups_culled_through()
        {
            // Opacity-only compositor frames keep the visibility index hot;
            // projection or topology changes re-derive its retained bounds.
            if let Some(mut visibility) = carried.visibility.take() {
                // The tables are stored back as they are. A frame that
                // refreshes bounds because a layer, a pending promotion or
                // a binding moved has `changed`, and set them aside above;
                // one that comes only because a delta left the
                // compositor's projection dirty has written nothing they
                // read here, and holds the ones the delta's row left.
                self.store_derived(carried);
                Arc::make_mut(&mut visibility).refresh_bounds(self);
                self.set_derived_visibility(visibility);
            } else {
                self.store_derived(carried);
            }
        } else {
            self.store_derived(carried);
        }
        self.compositor.last_store_revision = Some(store.compositor_revision());
        self.compositor_projection_dirty = false;
        #[cfg(any(test, feature = "test-counters"))]
        entered.left(self);
        #[cfg(debug_assertions)]
        self.audit_retained_projection();
    }

    /// What a layer, a pending promotion or an isolation group presents
    /// moved what the nodes under it inherit, with no extraction: their
    /// transform, their opacity, the group they draw into.
    ///
    /// It is published as its own reason beside the restart of
    /// presentation, so an answer derived from the scene's projection
    /// ([`SceneChanges::PROJECTION`]) is derived again, and the projection
    /// tables `carried` holds are set aside here: no key voids them.
    fn presented_projection_changed(&mut self, carried: &mut scene::derived::SceneDerived) {
        self.presentation_changed(scene::change::ChangeSet::PRESENTED_PROJECTION);
        carried.retire_projection(scene::rows::StaleRows::every());
    }

    pub(in crate::scene) fn forget_compositor_node(&mut self, id: StableNodeId) {
        self.nodes.opacity_motion.remove(&id);
        self.nodes.filter_motion.remove(&id);
        if let Ok(reported) = self.filter_depth_reported.get_mut()
            && !reported.is_empty()
        {
            reported.remove(&id);
        }
        self.compositor.layers.remove(&id);
        self.compositor.pending.remove(&id);
        self.compositor.phases.remove(&id);
        self.compositor.requested.remove(&id);
    }

    pub(in crate::scene) fn retain_compositor_requests(&mut self, node: &SceneNodeMeta) {
        if node.compositor_meta().is_some_and(|c| c.request_layer) {
            self.compositor.requested.insert(node.id);
        } else {
            self.compositor.requested.remove(&node.id);
        }
    }
}

pub(super) fn make_layer(
    node: StableNodeId,
    z_index: i32,
    snapshot: LayerSnapshot,
    surface_generation: u64,
) -> CompositorLayer {
    CompositorLayer {
        id: CompositorLayerId::from_node(node),
        node,
        kind: snapshot.kind,
        transform: snapshot.transform,
        opacity: snapshot.opacity,
        clip: snapshot.clip,
        effect: snapshot.effect,
        motion_streak: snapshot.motion_streak,
        bindings: snapshot.bindings,
        surface_generation,
        z_index,
    }
}

pub(super) fn hold_elapsed(now: Duration, since: Duration, hold: Duration) -> bool {
    now.saturating_sub(since) >= hold
}
