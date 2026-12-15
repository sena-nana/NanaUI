//! Presentation color-space profile negotiation and working target formats.

use super::*;

/// Final surface encoding for the linear-scRGB Scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScenePresentationColorSpace {
    Srgb,
    DisplayP3,
    ExtendedSrgbLinear,
    ExtendedSrgb,
    ExtendedDisplayP3,
    /// BT.2100 HDR10 signal: BT.2020 primaries with absolute PQ encoding.
    Bt2100Pq,
    /// BT.2100 HLG signal: BT.2020 primaries with relative HLG encoding.
    Bt2100Hlg,
}

/// Host-resolved target profile. Scene primitives are always composed as
/// premultiplied linear scRGB; this describes only the output boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScenePresentationProfile {
    pub target_format: GpuTextureFormat,
    pub color_space: ScenePresentationColorSpace,
    /// Keep a linear fp16 working target when a requested HDR profile fell
    /// back to SDR, so the final pass can still apply its highlight shoulder.
    pub force_float_working: bool,
    /// Compatibility mode for offscreen/test callers that historically pass
    /// a non-sRGB unorm target and expect the linear Scene bytes directly.
    direct_linear: bool,
}

/// Keep the clear used for the linear working target and the clear used for
/// the presentation target identical, even when a public viewport was built
/// from malformed input. RGB remains extended (negative and over-white are
/// valid scRGB values), while alpha is a finite coverage value.
pub(super) fn normalize_clear_color(mut color: [f32; 4]) -> [f32; 4] {
    for channel in &mut color {
        if !channel.is_finite() {
            *channel = 0.0;
        }
    }
    color[3] = color[3].clamp(0.0, 1.0);
    color
}

pub(super) fn clear_color_is_extended(color: [f32; 4]) -> bool {
    const EPS: f32 = 1.0e-3;
    if color[3].is_finite() && color[3] <= 0.0 {
        return false;
    }
    color[..3]
        .iter()
        .any(|c| c.is_finite() && (*c < -EPS || *c > 1.0 + EPS))
}

pub(super) fn scene_uses_float_host_texture(
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
) -> bool {
    let Some(host_textures) = host_textures else {
        return false;
    };
    let Ok(plan) = scene.frame_plan() else {
        return false;
    };
    plan.custom_nodes.iter().any(|id| {
        scene
            .primitive(*id)
            .and_then(|primitive| match &primitive.kind {
                ScenePrimitiveKind::HostTexture { texture, .. } => {
                    host_textures.get(texture.slot.as_ref())
                }
                _ => None,
            })
            .is_some_and(|binding| binding.texture.format() == GpuTextureFormat::RGBA16_FLOAT)
    })
}

impl ScenePresentationProfile {
    pub(crate) fn effective_for_frame(
        self,
        scene: &UiScene,
        clear_color: [f32; 4],
        host_textures: Option<&HostTextureRegistry>,
    ) -> Self {
        if self.is_direct_linear() || self.requires_float_working_target() {
            return self;
        }
        if scene.has_extended_color()
            || clear_color_is_extended(clear_color)
            || scene_uses_float_host_texture(scene, host_textures)
        {
            self.with_force_float_working()
        } else {
            self
        }
    }

    /// Construct a host presentation profile. Scene composition stays in
    /// linear scRGB; the selected colour space is applied exactly once at the
    /// surface boundary. For a native surface, pass the format/colour-space
    /// pair returned by its capability table; offscreen callers may choose an
    /// untyped target when they want the painter to own the transfer function.
    /// BT.2100 PQ/HLG profiles should use an untyped target; the surface
    /// resolver only negotiates those encodings on untyped formats.
    pub const fn new(
        target_format: GpuTextureFormat,
        color_space: ScenePresentationColorSpace,
    ) -> Self {
        Self {
            target_format,
            color_space,
            force_float_working: false,
            direct_linear: false,
        }
    }

    pub const fn sdr(target_format: GpuTextureFormat) -> Self {
        Self {
            target_format,
            color_space: ScenePresentationColorSpace::Srgb,
            force_float_working: false,
            direct_linear: false,
        }
    }

    /// Linear values written to `target_format` as they are, with no
    /// transfer at the boundary: for a non-sRGB target whose reader expects
    /// linear bytes (a readback that compares them, a consumer that encodes
    /// for itself). It is also what a device without a float working target
    /// falls back to. On an sRGB target it is [`Self::sdr`].
    pub fn raw_linear(target_format: GpuTextureFormat) -> Self {
        Self {
            target_format,
            color_space: ScenePresentationColorSpace::Srgb,
            force_float_working: false,
            direct_linear: !target_format.is_srgb(),
        }
    }

    pub(crate) const fn is_direct_linear(self) -> bool {
        self.direct_linear
    }

    pub const fn with_force_float_working(self) -> Self {
        Self {
            force_float_working: true,
            ..self
        }
    }

    pub(crate) fn requires_float_working_target(self) -> bool {
        !self.direct_linear
            && (self.force_float_working
                || !matches!(
                    (self.color_space, self.target_format.is_srgb()),
                    (ScenePresentationColorSpace::Srgb, true)
                ))
    }

    pub fn working_format(self) -> GpuTextureFormat {
        if self.requires_float_working_target() {
            GpuTextureFormat::RGBA16_FLOAT
        } else {
            self.target_format
        }
    }
}

/// Validate `requested` against `gpu`'s renderable, blendable, and filterable
/// format capabilities before any pipeline or render target is created.
///
/// When an optional float working target (`RGBA16_FLOAT`) is requested or
/// auto-promoted on a device that cannot render, blend, and filter `Rgba16Float`,
/// this cleanly falls back to a direct target profile when `target_format` is
/// blendable+filterable and emits `gpu.format.fallback`. If `target_format`
/// itself is unrenderable, returns `Err(ScenePaintError::UnsupportedFormat)`.
pub(crate) fn negotiate_presentation_for_gpu(
    gpu: &GpuContext,
    requested: ScenePresentationProfile,
) -> Result<ScenePresentationProfile, ScenePaintError> {
    let target_raw = __framework::format_to_wgpu(requested.target_format);
    if !__framework::supports_renderable_format(gpu, target_raw, false, false) {
        return Err(ScenePaintError::UnsupportedFormat {
            format: requested.target_format,
            detail: String::from("target format does not support RENDER_ATTACHMENT on this device"),
        });
    }
    let working = requested.working_format();
    let working_raw = __framework::format_to_wgpu(working);
    if __framework::supports_renderable_format(gpu, working_raw, true, true) {
        return Ok(requested);
    }
    if working != requested.target_format
        && __framework::supports_renderable_format(gpu, target_raw, true, true)
    {
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::FORMAT_FALLBACK);
        return Ok(if requested.target_format.is_srgb() {
            ScenePresentationProfile::sdr(requested.target_format)
        } else {
            ScenePresentationProfile::raw_linear(requested.target_format)
        });
    }
    Err(ScenePaintError::UnsupportedFormat {
        format: working,
        detail: String::from(
            "working format does not support renderable, blendable, filterable attachments on this device",
        ),
    })
}

impl ScenePresentationProfile {
    /// Surface clear matching the final presentation transfer.  The dynamic
    /// HDR parameters are deliberately supplied separately from the profile:
    /// changing display headroom must not invalidate a painter/pipeline cache
    /// keyed by [`ScenePresentationProfile`].
    #[allow(clippy::excessive_precision)]
    pub(crate) fn surface_clear_with_parameters(
        self,
        color: [f32; 4],
        encoding: AlphaEncoding,
        parameters: ScenePresentationParameters,
    ) -> wgpu::Color {
        let color = normalize_clear_color(color);
        if self.is_direct_linear() {
            return wgpu::Color {
                r: (color[0] * color[3]) as f64,
                g: (color[1] * color[3]) as f64,
                b: (color[2] * color[3]) as f64,
                a: color[3] as f64,
            };
        }
        let alpha = color[3].clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return wgpu::Color::TRANSPARENT;
        }
        let mut rgb = [color[0], color[1], color[2]];
        let sdr_space = matches!(
            self.color_space,
            ScenePresentationColorSpace::Srgb | ScenePresentationColorSpace::DisplayP3
        );
        let headroom = if self.force_float_working || sdr_space {
            1.0
        } else {
            parameters.headroom()
        };
        let gamut_transform = self.force_float_working || sdr_space;
        let encode = |value: f32| {
            let sign = value.signum();
            let absolute = value.abs();
            sign * if absolute <= 0.0031308 {
                absolute * 12.92
            } else {
                1.055 * absolute.powf(1.0 / 2.4) - 0.055
            }
        };
        let decode = |value: f32| {
            let sign = value.signum();
            let absolute = value.abs();
            sign * if absolute <= 0.04045 {
                absolute / 12.92
            } else {
                ((absolute + 0.055) / 1.055).powf(2.4)
            }
        };
        if matches!(self.color_space, ScenePresentationColorSpace::Srgb)
            && !self.force_float_working
            && encoding == AlphaEncoding::Linear
            && self.target_format.is_srgb()
            && !clear_color_is_extended(color)
        {
            return wgpu::Color {
                r: (color[0] * alpha) as f64,
                g: (color[1] * alpha) as f64,
                b: (color[2] * alpha) as f64,
                a: alpha as f64,
            };
        }
        if self.force_float_working || sdr_space {
            // SDR output has no room above white whatever the display reports:
            // scale over-white highlights as a whole to preserve hue.
            rgb = tone_map_headroom_rgb(rgb, 1.0);
        } else if matches!(
            self.color_space,
            ScenePresentationColorSpace::ExtendedSrgbLinear
                | ScenePresentationColorSpace::ExtendedSrgb
                | ScenePresentationColorSpace::ExtendedDisplayP3
                | ScenePresentationColorSpace::Bt2100Pq
                | ScenePresentationColorSpace::Bt2100Hlg
        ) {
            // All HDR profiles share the same scene-linear shoulder.  The
            // extended-scRGB targets keep their linear intermediate, while
            // PQ/HLG then apply their transfer function below.  Keeping this
            // mapping here makes headroom=1 the SDR-limit behaviour for every
            // HDR output contract.
            rgb = tone_map_headroom_rgb(rgb, headroom);
        }
        if matches!(
            self.color_space,
            ScenePresentationColorSpace::DisplayP3 | ScenePresentationColorSpace::ExtendedDisplayP3
        ) {
            rgb = presentation_color::linear_srgb_to_p3(rgb);
        }
        if gamut_transform {
            rgb = presentation_color::gamut_map_rgb(rgb);
        }
        if matches!(
            self.color_space,
            ScenePresentationColorSpace::ExtendedSrgbLinear
        ) {
            let white = parameters.extended_linear_white();
            rgb = rgb.map(|value| value * white);
        }
        let encoded = match self.color_space {
            ScenePresentationColorSpace::ExtendedSrgbLinear => rgb,
            ScenePresentationColorSpace::Bt2100Pq => {
                let rgb = presentation_color::gamut_map_bt2020_rgb(linear_sc_rgb_to_bt2020(rgb));
                rgb.map(|value| pq_encode_nits(value * parameters.reference_white_nits()))
            }
            ScenePresentationColorSpace::Bt2100Hlg => {
                let rgb = presentation_color::gamut_map_bt2020_rgb(linear_sc_rgb_to_bt2020(rgb));
                presentation_color::hlg_encode_display(
                    rgb.map(|value| value * parameters.reference_white_nits() / 1_000.0),
                )
            }
            _ => rgb.map(encode),
        };
        let linear_premult = rgb.map(|value| value * alpha);
        let encoded_premult = encoded.map(|value| value * alpha);
        let output = if matches!(
            self.color_space,
            ScenePresentationColorSpace::ExtendedSrgbLinear
        ) {
            // Extended-linear targets own no transfer function. Keep the
            // tone-mapped scene value linear, including for gamma alpha;
            // shader mode 2 follows this same raw-linear contract.
            linear_premult
        } else if matches!(
            self.color_space,
            ScenePresentationColorSpace::Bt2100Pq | ScenePresentationColorSpace::Bt2100Hlg
        ) {
            // BT.2100 surfaces carry the transfer-encoded signal directly.
            // They are normally untyped RGB10A2/FP16; applying an sRGB
            // attachment transfer to a PQ/HLG code would be incorrect. If a
            // caller constructs an invalid typed-sRGB combination manually,
            // pre-decode the clear so the attachment's OETF still produces
            // the requested BT.2100 code.
            if self.target_format.is_srgb() {
                encoded_premult.map(decode)
            } else {
                encoded_premult
            }
        } else if self.target_format.is_srgb() && encoding == AlphaEncoding::Gamma {
            // A typed sRGB attachment applies its OETF in hardware. Gamma
            // alpha therefore stores the encoded-straight colour multiplied
            // by alpha, and the CPU clear must provide the corresponding
            // linear attachment value.
            encoded_premult.map(decode)
        } else if self.target_format.is_srgb() {
            // Linear alpha stores OETF(linear * alpha) in the typed target;
            // its hardware transfer performs that OETF after the clear.
            linear_premult
        } else if encoding == AlphaEncoding::Gamma {
            encoded_premult
        } else {
            // Unorm P3/extended targets have no hardware transfer. Match the
            // presentation shader's Linear path: encode the premultiplied
            // linear value, rather than encoding straight colour first.
            linear_premult.map(encode)
        };
        wgpu::Color {
            r: output[0] as f64,
            g: output[1] as f64,
            b: output[2] as f64,
            a: alpha as f64,
        }
    }
}
