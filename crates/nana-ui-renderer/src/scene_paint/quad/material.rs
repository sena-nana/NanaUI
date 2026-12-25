//! Runtime WGSL surface/border material compilation and cache eviction.

use super::*;

impl QuadPipeline {
    pub(super) fn prepare_material_pipeline(
        &mut self,
        device: &wgpu::Device,
        background: Option<&nana_ui_core::MaterialRef>,
        border: Option<&nana_ui_core::MaterialRef>,
        masked: bool,
    ) {
        let bg = background.map_or(0, |m| m.program().key());
        let br = border.map_or(0, |m| m.program().key());
        // A refused program is never compiled, and nothing is cached for it,
        // so it compiles once the host admits it again.
        if !self.admitted(bg, br) {
            return;
        }
        let key = (bg, br, masked);
        if self.material_pipelines.contains_key(&key) {
            return;
        }
        let background = background.map(|m| std::sync::Arc::clone(m.program()));
        let border = border.map(|m| std::sync::Arc::clone(m.program()));
        let programs = background.iter().chain(&border).collect::<Vec<_>>();
        #[cfg(feature = "runtime-wgsl")]
        let built = {
            let layouts = [
                self.bind_layout.clone(),
                self.motion_layout.clone(),
                self.material_device.layout.clone(),
            ];
            let (worker, format) = (device.clone(), self.format);
            let (background, border) = (background.clone(), border.clone());
            self.material_device.pipeline((if masked{21}else{1}, format, 1, bg, br), &programs, device, self.material_waker.as_ref(), move || {
                let device = worker;
                if background.as_ref().is_some_and(|m| m.source.len()>65536) || border.as_ref().is_some_and(|m| m.source.len()>65536) { return None; }
                let mut source = quad_shader();
                if let Some(material) = background.as_ref().filter(|_|!masked) {
                    let author = scene_paint::material::program_source(material, "nm_bg_", 2)?;
                    source.push_str(&author);
                    source = source.replace("var mixed_color: vec4<f32> = compose_quad_fill(input.color, local_uv, paint);", "var mixed_color: vec4<f32> = compose_quad_fill(input.color, local_uv, paint); let nm_bg = nm_bg_material(nm_bg_MaterialInput((input.local_pos - input.pos) / globals.scale, local_uv, input.scale / globals.scale, vec2<f32>(0.), vec4<f32>(mixed_color.rgb / max(mixed_color.a, 0.00001), 1.), 1., vec2<f32>(0.), input.scale / globals.scale)); mixed_color = vec4<f32>(nm_bg.rgb * clamp(nm_bg.a, 0., 1.), clamp(nm_bg.a, 0., 1.)) * mixed_color.a;");
                }
                if let Some(material) = border.as_ref().filter(|_|!masked) {
                    let author = scene_paint::material::program_source(material, "nm_br_", 3)?;
                    source.push_str(&author);
                    source = source.replace("var cover = clamp(0.5 + inner_dist, 0.0, 1.0);", "let nm_br = nm_br_material(nm_br_MaterialInput((input.local_pos - input.pos) / globals.scale, local_uv, input.scale / globals.scale, vec2<f32>(0.), vec4<f32>(edge_color.rgb / max(edge_color.a, 0.00001), 1.), 1., vec2<f32>(0.), input.scale / globals.scale)); edge_color = vec4<f32>(nm_br.rgb * clamp(nm_br.a, 0., 1.), clamp(nm_br.a, 0., 1.)) * edge_color.a; var cover = clamp(0.5 + inner_dist, 0.0, 1.0);");
                }
                if masked {
                    let mut expression=String::from("1.");
                    for (i,m) in [&background,&border].into_iter().enumerate() {
                        if let Some(m)=m {
                            let prefix=format!("nm_mask{i}_");
                            source.push_str(&scene_paint::material::program_source(m,&prefix,2+i as u32)?);
                            expression.push_str(&format!(" * clamp(nm_mask{i}_material(nm_mask{i}_MaterialInput(select(mask_local,mask_local-quad_presentation_target(paint, {i}u).xy,quad_presentation_params(paint, {i}u).y>0.),select(local_uv,(mask_local-quad_presentation_target(paint, {i}u).xy)/max(quad_presentation_target(paint, {i}u).zw,vec2<f32>(1.)),quad_presentation_params(paint, {i}u).y>0.),select(input.scale/globals.scale,quad_presentation_target(paint, {i}u).zw,quad_presentation_params(paint, {i}u).y>0.),local_uv,vec4<f32>(1.),quad_presentation_params(paint, {i}u).x,mask_local-quad_presentation_target(paint, {i}u).xy,quad_presentation_target(paint, {i}u).zw)).a,0.,1.)"));
                        }
                    }
                    source=source.replace("let paint = paint_buffer.items[input.paint_index];",&format!("let paint = paint_buffer.items[input.paint_index]; let mask_local=(input.local_pos-input.pos)/globals.scale; let local_uv=(input.local_pos-input.pos)/max(input.scale,vec2<f32>(0.0001)); let presentation_mask={expression};"));
                    // The original shader also declares local_uv; keep one declaration.
                    source=source.replace("    let local_uv = (input.local_pos - input.pos) / max(input.scale, vec2(0.0001));","");
                    source=source.replace("return quad_color * fade;","return quad_color * fade * presentation_mask;")
                        .replace("under * shadow_alpha * polygon_cover) * fade;","under * shadow_alpha * polygon_cover) * fade * presentation_mask;");
                }
                // Keep both resource groups in the adapter layout, even when a
                // material only uses one slot; bind a live instance to the other.
                let [bind, motion, material] = &layouts;
                let layout=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label:Some("surface material"), bind_group_layouts:&[Some(bind), Some(motion), Some(material), Some(material)], immediate_size:0 });
                let program = scene_paint::wgsl::Program::material("surface material", source);
                try_solid_pipeline(&device, &program, &layout, format).ok()
            })
        };
        #[cfg(not(feature = "runtime-wgsl"))]
        let built = self.material_device.pipeline(
            (if masked { 21 } else { 1 }, self.format, 1, bg, br),
            &programs,
            device,
            self.material_waker.as_ref(),
            || None,
        );
        // Still compiling: paint natively and ask again next frame.
        if let scene_paint::material::MaterialPipeline::Ready(pipeline) = built {
            self.material_pipelines.insert(key, pipeline);
        }
    }

    pub(in crate::scene_paint) fn set_material_waker(
        &mut self,
        wake: scene_paint::material::MaterialWaker,
    ) {
        self.material_waker = Some(wake);
    }

    /// Whether the host's material policy lets both programs (0: none) run.
    pub(super) fn admitted(&self, background: u64, border: u64) -> bool {
        [background, border]
            .into_iter()
            .all(|program| program == 0 || self.material_device.admit(program))
    }

    pub(in crate::scene_paint) fn has_materials(&self, target: &QuadPipelineTarget) -> bool {
        target
            .pending_materials
            .iter()
            .any(|&(bg, br, _)| bg != 0 || br != 0)
    }

    pub(in crate::scene_paint) fn has_uncompiled_admitted_materials(
        &self,
        target: &QuadPipelineTarget,
    ) -> bool {
        target
            .pending_materials
            .iter()
            .any(|&(bg_inst, br_inst, masked)| {
                if bg_inst == 0 && br_inst == 0 {
                    return false;
                }
                let bg = self
                    .material_refs
                    .get(&bg_inst)
                    .and_then(nana_ui_core::MaterialRef::upgrade)
                    .map_or(0, |m| m.program().key());
                let br = self
                    .material_refs
                    .get(&br_inst)
                    .and_then(nana_ui_core::MaterialRef::upgrade)
                    .map_or(0, |m| m.program().key());
                (bg != 0 || br != 0)
                    && self.admitted(bg, br)
                    && !self.material_pipelines.contains_key(&(bg, br, masked))
            })
    }

    pub(super) fn prune_materials(&mut self) {
        if self.material_refs.is_empty()
            && self.material_bindings.is_empty()
            && self.material_pipelines.is_empty()
        {
            return;
        }
        let before = self.material_refs.len();
        self.material_refs
            .retain(|_, value| value.strong_count() > 0);
        self.material_bindings
            .retain(|key, _| self.material_refs.contains_key(key));
        let programs: HashSet<_> = self
            .material_refs
            .values()
            .filter_map(nana_ui_core::MaterialRef::upgrade)
            .map(|m| m.program().key())
            .collect();
        self.material_pipelines.retain(|(a, b, _), _| {
            (*a == 0 || programs.contains(a)) && (*b == 0 || programs.contains(b))
        });
        if self.material_refs.len() < before {
            self.material_device.trim();
        }
    }
}
