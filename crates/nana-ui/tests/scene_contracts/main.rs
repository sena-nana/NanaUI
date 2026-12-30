mod authored_paint_colors;
mod built_from_above;
mod child_placement_records;
mod compositor_world;
mod corner_shape;
mod deep_tree_stack;
mod derived_counts_contracts;
mod editable_text_node;
mod empty_text_field;
mod glyph_presentation;
mod group_fade;
mod image_viewer_content_order;
mod inline_content;
mod late_insert;
#[cfg(feature = "rich-text")]
mod markdown_contracts;
mod menu_motion;
mod modal_body_copy_fits;
mod modal_motion;
mod modal_surface_paint;
mod moved_extraction;
mod percent_transform;
mod popover_trigger_style;
mod presented_golden;
mod quiet_text_beside_labels;
mod reclassified_paint_order;
mod reorder_preview_stacking;
mod reparented_subtree;
mod retained_text_node;
mod rich_preedit_pointer;
mod rich_text_editor;
mod rich_text_spans;
mod scene_widget_visuals;
mod scroll_edge_fade;
mod select_popup_hit;
mod sidebar_row_label_paints_once;
mod stacking_context_order;
mod stacking_level_order;
mod sticky_scroll;
mod turned_container;
mod viewport_frames;
mod workspace_resize_handle;

/// The primitives of `scene` in paint order, each with its place among the
/// document orders for the number: a scene that was edited numbers its nodes
/// otherwise than one built at once, in the same order.
fn primitives_by_place(scene: &nana_ui_scene::UiScene) -> Vec<nana_ui_scene::ScenePrimitive> {
    let orders: std::collections::BTreeSet<usize> = scene
        .primitives()
        .map(|primitive| primitive.document_order)
        .collect();
    let place: std::collections::BTreeMap<usize, usize> = orders.into_iter().zip(0..).collect();
    scene
        .primitives()
        .cloned()
        .map(|mut primitive| {
            primitive.document_order = place[&primitive.document_order];
            primitive
        })
        .collect()
}
