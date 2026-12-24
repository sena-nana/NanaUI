//! CSS Transforms (`transform`, `transform-origin`, `transform-box`,
//! `perspective`, `perspective-origin`, `transform-style`, `backface-visibility`)
//! parsed directly from `&[ComponentValue]`.
//!
//! Behaviour this module guarantees:
//! - Handles nested functions like `translateX(calc(10px + 5px))` cleanly via
//!   `ComponentValue::Function` trees (never truncates at the first `)`!).
//! - Implements `scaleZ(z)` properly (previously marked `used_3d` and then fell
//!   through to `_ => return None`).

use crate::properties::DeclState;
use nana_ui_core::{
    BackfaceVisibility, CalcExpr, CalcExprRef, ComparedTranslation, LengthSpec, PaintMat4,
    PaintTransform, RelativeTranslation, SizedTransform, StyleOp, TransformBox, TransformOrigin,
    ViewportAxis, box_layout::intern_calc,
};

use crate::properties::CompileContext;
use crate::syntax::diag::{CssDiag, DiagCode};
use crate::syntax::parser::{
    ComponentValue, serialize_component_values, split_comma_groups, split_whitespace_items, trim_ws,
};
use crate::syntax::span::Span;
use crate::syntax::tokenizer::Token;
use crate::syntax::values::{parse_angle_deg_or_zero, parse_length_spec};

/// Parsed CSS `transform` result: a 2D affine matrix, one that also moves by
/// lengths of the box or the viewport, or a 4×4 3D matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParsedTransform {
    Affine(PaintTransform),
    Sized(SizedTransform),
    Mat4(PaintMat4),
}

pub(crate) fn parse_transform_property(
    prop: &str,
    values: &[ComponentValue],
    span: Span,
    ctx: &CompileContext,
    state: &mut DeclState,
) -> Option<Result<Vec<StyleOp>, CssDiag>> {
    match prop {
        "transform" => Some(compile_transform(values, span, ctx, state)),
        "transform-origin" => Some(compile_transform_origin(values, span, true)),
        "perspective-origin" => Some(compile_transform_origin(values, span, false)),
        "transform-box" => Some(compile_transform_box(values, span)),
        "perspective" => Some(compile_perspective(values, span, ctx)),
        "transform-style" => Some(compile_transform_style(values, span)),
        "backface-visibility" => Some(compile_backface_visibility(values, span)),
        _ => None,
    }
}

fn compile_transform(
    values: &[ComponentValue],
    span: Span,
    ctx: &CompileContext,
    state: &mut DeclState,
) -> Result<Vec<StyleOp>, CssDiag> {
    let trimmed = trim_ws(values);
    if trimmed.is_empty() {
        return Err(CssDiag::error(
            span,
            DiagCode::InvalidValue,
            "empty `transform` value",
        ));
    }
    if let [cv] = trimmed
        && cv
            .as_ident()
            .is_some_and(|id| id.eq_ignore_ascii_case("none"))
    {
        return Ok(transform_ops(None, None, None));
    }
    match parse_transform_values(trimmed, ctx) {
        Some(ParsedTransform::Affine(affine)) => {
            let next = (!affine.is_identity()).then_some(affine);
            Ok(transform_ops(next, None, None))
        }
        // Kept when its pixels are the identity: the relative lengths add to it.
        Some(ParsedTransform::Sized(sized)) => {
            Ok(transform_ops(Some(sized.px), Some(sized.relative), None))
        }
        Some(ParsedTransform::Mat4(mat)) => Ok(transform_ops(None, None, Some(mat))),
        None => {
            // Fail closed: a list holding a function the engine cannot
            // represent clears the transform instead of applying part of it.
            let raw = serialize_component_values(trimmed).trim().to_string();
            state.unsupported(span, "transform", &raw);
            Ok(transform_ops(None, None, None))
        }
    }
}

/// One `transform` declaration sets every part, so the cascade replaces an
/// earlier one whole.
fn transform_ops(
    transform: Option<PaintTransform>,
    relative: Option<RelativeTranslation>,
    mat: Option<PaintMat4>,
) -> Vec<StyleOp> {
    vec![
        StyleOp::Transform(transform),
        StyleOp::RelativeTranslation(relative),
        StyleOp::Transform3d(mat),
    ]
}

/// Parse a CSS `transform` function list directly from `&[ComponentValue]`.
pub fn parse_transform_values(
    values: &[ComponentValue],
    ctx: &CompileContext,
) -> Option<ParsedTransform> {
    let trimmed = trim_ws(values);
    if trimmed.is_empty() {
        return None;
    }
    let mut result = PaintMat4::IDENTITY;
    // What relative lengths move the list by so far, in the space it lands in.
    let mut relative = RelativeTranslation::ZERO;
    let mut used_3d = false;
    let mut saw_any = false;

    for cv in trimmed {
        if cv.is_whitespace() {
            continue;
        }
        let ComponentValue::Function { name, args, .. } = cv else {
            return None;
        };
        saw_any = true;
        let lower = name.to_ascii_lowercase();
        used_3d |= matches!(
            lower.as_str(),
            "rotatex"
                | "rotatey"
                | "rotate3d"
                | "perspective"
                | "matrix3d"
                | "translatez"
                | "translate3d"
                | "scale3d"
                | "scalez"
        );
        let arg_groups = split_comma_groups(args);
        let mut moved = RelativeTranslation::ZERO;
        let next = match lower.as_str() {
            "translate" => match arg_groups.as_slice() {
                [x] => {
                    let x = parse_move_length(x, ctx)?;
                    moved = moved_by(&x, &MoveLength::default());
                    PaintMat4::translation(x.px, 0.0, 0.0)
                }
                [x, y] => {
                    let (x, y) = (parse_move_length(x, ctx)?, parse_move_length(y, ctx)?);
                    moved = moved_by(&x, &y);
                    PaintMat4::translation(x.px, y.px, 0.0)
                }
                _ => return None,
            },
            "translatex" => {
                let [x] = arg_groups.as_slice() else {
                    return None;
                };
                let x = parse_move_length(x, ctx)?;
                moved = moved_by(&x, &MoveLength::default());
                PaintMat4::translation(x.px, 0.0, 0.0)
            }
            "translatey" => {
                let [y] = arg_groups.as_slice() else {
                    return None;
                };
                let y = parse_move_length(y, ctx)?;
                moved = moved_by(&MoveLength::default(), &y);
                PaintMat4::translation(0.0, y.px, 0.0)
            }
            "translatez" => {
                let [z] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::translation(0.0, 0.0, parse_tx_len(z, ctx)?)
            }
            "translate3d" => {
                let [x, y, z] = arg_groups.as_slice() else {
                    return None;
                };
                let (x, y) = (parse_move_length(x, ctx)?, parse_move_length(y, ctx)?);
                moved = moved_by(&x, &y);
                PaintMat4::translation(x.px, y.px, parse_tx_len(z, ctx)?)
            }
            "scale" => match arg_groups.as_slice() {
                [x] => {
                    let s = parse_scale_factor(x)?;
                    PaintMat4::scaling(s, s, 1.0)
                }
                [x, y] => PaintMat4::scaling(parse_scale_factor(x)?, parse_scale_factor(y)?, 1.0),
                _ => return None,
            },
            "scalex" => {
                let [x] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::scaling(parse_scale_factor(x)?, 1.0, 1.0)
            }
            "scaley" => {
                let [y] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::scaling(1.0, parse_scale_factor(y)?, 1.0)
            }
            "scalez" => {
                let [z] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::scaling(1.0, 1.0, parse_scale_factor(z)?)
            }
            "scale3d" => {
                let [x, y, z] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::scaling(
                    parse_scale_factor(x)?,
                    parse_scale_factor(y)?,
                    parse_scale_factor(z)?,
                )
            }
            "rotate" | "rotatez" => {
                let [a] = arg_groups.as_slice() else {
                    return None;
                };
                let rad = parse_angle_deg_or_zero(a)?.to_radians();
                PaintMat4::rotate_z(rad)
            }
            "rotatex" => {
                let [a] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::rotate_x(parse_angle_deg_or_zero(a)?.to_radians())
            }
            "rotatey" => {
                let [a] = arg_groups.as_slice() else {
                    return None;
                };
                PaintMat4::rotate_y(parse_angle_deg_or_zero(a)?.to_radians())
            }
            "rotate3d" => {
                let [x, y, z, a] = arg_groups.as_slice() else {
                    return None;
                };
                let vx = parse_number(x)?;
                let vy = parse_number(y)?;
                let vz = parse_number(z)?;
                let rad = parse_angle_deg_or_zero(a)?.to_radians();
                PaintMat4::rotate3d(vx, vy, vz, rad)?
            }
            "perspective" => {
                let [d] = arg_groups.as_slice() else {
                    return None;
                };
                let px = parse_tx_len(d, ctx)?;
                PaintMat4::perspective(px)?
            }
            "skew" => match arg_groups.as_slice() {
                [x] => {
                    let tx = parse_angle_deg_or_zero(x)?.to_radians().tan();
                    PaintMat4::from_affine(PaintTransform {
                        c: tx,
                        ..PaintTransform::default()
                    })
                }
                [x, y] => {
                    let tx = parse_angle_deg_or_zero(x)?.to_radians().tan();
                    let ty = parse_angle_deg_or_zero(y)?.to_radians().tan();
                    PaintMat4::from_affine(PaintTransform {
                        b: ty,
                        c: tx,
                        ..PaintTransform::default()
                    })
                }
                _ => return None,
            },
            "skewx" => {
                let [x] = arg_groups.as_slice() else {
                    return None;
                };
                let tx = parse_angle_deg_or_zero(x)?.to_radians().tan();
                PaintMat4::from_affine(PaintTransform {
                    c: tx,
                    ..PaintTransform::default()
                })
            }
            "skewy" => {
                let [y] = arg_groups.as_slice() else {
                    return None;
                };
                let ty = parse_angle_deg_or_zero(y)?.to_radians().tan();
                PaintMat4::from_affine(PaintTransform {
                    b: ty,
                    ..PaintTransform::default()
                })
            }
            "matrix" => {
                if arg_groups.len() != 6 {
                    return None;
                }
                let mut v = [0.0f32; 6];
                for (slot, g) in v.iter_mut().zip(&arg_groups) {
                    *slot = parse_number(g)?;
                }
                PaintMat4::from_affine(PaintTransform {
                    a: v[0],
                    b: v[1],
                    c: v[2],
                    d: v[3],
                    e: v[4],
                    f: v[5],
                })
            }
            "matrix3d" => {
                if arg_groups.len() != 16 {
                    return None;
                }
                let mut m = [0.0f32; 16];
                for (slot, g) in m.iter_mut().zip(&arg_groups) {
                    *slot = parse_number(g)?;
                }
                PaintMat4::from_matrix3d(m)?
            }
            _ => return None,
        };
        if !moved.is_zero() {
            // After a turn out of the plane the move would leave it too.
            let sized = SizedTransform {
                px: in_plane(result)?,
                relative,
            };
            let step = SizedTransform {
                px: PaintTransform::IDENTITY,
                relative: moved,
            };
            relative = sized.then(step).relative;
        }
        result = result.then(next);
    }

    if !saw_any || !result.m.iter().all(|v| v.is_finite()) {
        return None;
    }
    if !relative.is_zero() {
        // Relative lengths have only a 2D form; `translate3d(-50%, 0, 0)` is
        // one.
        let px = in_plane(result)?;
        let linear = [relative.ew, relative.eh, relative.fw, relative.fh];
        return linear
            .iter()
            .chain(&relative.vw)
            .chain(&relative.vh)
            .all(|v| v.is_finite())
            .then_some(ParsedTransform::Sized(SizedTransform { px, relative }));
    }
    if !used_3d {
        let affine = result.as_affine()?;
        return [affine.a, affine.b, affine.c, affine.d, affine.e, affine.f]
            .into_iter()
            .all(f32::is_finite)
            .then_some(ParsedTransform::Affine(affine));
    }
    Some(ParsedTransform::Mat4(result))
}

/// `mat` as a 2D transform when it keeps the box in its own plane. Out of it,
/// a parent's `perspective` would show the difference.
fn in_plane(mat: PaintMat4) -> Option<PaintTransform> {
    [mat.m[2], mat.m[6], mat.m[14]]
        .iter()
        .all(|z| *z == 0.0)
        .then(|| mat.as_affine())
        .flatten()
}

/// A length of `translate()` along one axis: pixels, and what it adds by the
/// box's size along that axis and by the viewport.
#[derive(Default)]
struct MoveLength {
    px: f32,
    of_box: f32,
    vw: f32,
    vh: f32,
    /// The whole length instead, when it compares sizes.
    compared: Option<CalcExprRef>,
}

/// A move by `x` across and `y` down.
fn moved_by(x: &MoveLength, y: &MoveLength) -> RelativeTranslation {
    RelativeTranslation {
        ew: x.of_box,
        fh: y.of_box,
        vw: [x.vw, y.vw],
        vh: [x.vh, y.vh],
        compared: ComparedTranslation {
            ew: x.compared,
            fh: y.compared,
            ..ComparedTranslation::NONE
        },
        ..RelativeTranslation::ZERO
    }
}

fn parse_move_length(values: &[ComponentValue], ctx: &CompileContext) -> Option<MoveLength> {
    let spec = parse_length_spec(values)?;
    let expr = match spec {
        LengthSpec::Calc(expr) => expr.inner().clone(),
        _ => spec.as_atom()?.to_calc_expr(),
    };
    // Lengths of the viewport stay ones even where the context has a
    // viewport: they follow it when it changes size.
    if !expr.reads_percent() && !expr.depends_on_viewport() {
        return Some(MoveLength {
            px: ctx.resolve_length_px(spec)?,
            ..MoveLength::default()
        });
    }
    if compares(&expr) {
        let length = LengthSpec::Calc(intern_calc(Box::new(with_fonts(&expr, ctx))));
        length.resolve_with(Some(1.0), Some((1.0, 1.0)))?;
        let LengthSpec::Calc(compared) = length else {
            return None;
        };
        return Some(MoveLength {
            compared: Some(compared),
            ..MoveLength::default()
        });
    }
    // What is left is linear in each size it reads: a line through its value
    // at none of them.
    const SPAN: f32 = 1024.0;
    let at = |base, viewport| spec.resolve_with_fonts(Some(base), Some(viewport), ctx.font_sizes);
    let px = at(0.0, (0.0, 0.0))?;
    let slope = |end: Option<f32>| Some((end? - px) / SPAN);
    Some(MoveLength {
        px,
        of_box: slope(at(SPAN, (0.0, 0.0)))?,
        vw: slope(at(0.0, (SPAN, 0.0)))?,
        vh: slope(at(0.0, (0.0, SPAN)))?,
        compared: None,
    })
}

/// Whether `expr` compares sizes it reads: `min()`, `max()` or `clamp()` of
/// one, `vmin` and `vmax`. It is then not linear in them.
fn compares(expr: &CalcExpr) -> bool {
    match expr {
        CalcExpr::Viewport { axis, .. } => matches!(axis, ViewportAxis::Min | ViewportAxis::Max),
        CalcExpr::Binary { left, right, .. } => compares(left) || compares(right),
        CalcExpr::Neg(inner) => compares(inner),
        CalcExpr::Min(..) | CalcExpr::Max(..) | CalcExpr::Clamp { .. } => {
            expr.reads_percent() || expr.depends_on_viewport()
        }
        _ => false,
    }
}

/// `expr` with `em` and `rem` in pixels, as they are where they stand alone.
fn with_fonts(expr: &CalcExpr, ctx: &CompileContext) -> CalcExpr {
    let boxed = |expr: &CalcExpr| Box::new(with_fonts(expr, ctx));
    match expr {
        CalcExpr::Em(em) => CalcExpr::Px(em * ctx.font_sizes.element_px),
        CalcExpr::Rem(rem) => CalcExpr::Px(rem * ctx.font_sizes.root_px),
        CalcExpr::Binary { op, left, right } => CalcExpr::Binary {
            op: *op,
            left: boxed(left),
            right: boxed(right),
        },
        CalcExpr::Neg(inner) => CalcExpr::Neg(boxed(inner)),
        CalcExpr::Min(a, b) => CalcExpr::Min(boxed(a), boxed(b)),
        CalcExpr::Max(a, b) => CalcExpr::Max(boxed(a), boxed(b)),
        CalcExpr::Clamp { min, val, max } => CalcExpr::Clamp {
            min: boxed(min),
            val: boxed(val),
            max: boxed(max),
        },
        CalcExpr::Number(_)
        | CalcExpr::Px(_)
        | CalcExpr::Percent(_)
        | CalcExpr::Viewport { .. } => expr.clone(),
    }
}

fn parse_tx_len(values: &[ComponentValue], ctx: &CompileContext) -> Option<f32> {
    let spec = parse_length_spec(values)?;
    ctx.resolve_length_px(spec)
}

fn parse_number(values: &[ComponentValue]) -> Option<f32> {
    let [cv] = trim_ws(values) else {
        return None;
    };
    match cv.as_token()? {
        Token::Number { value, .. } if value.is_finite() => Some(*value as f32),
        _ => None,
    }
}

fn parse_scale_factor(values: &[ComponentValue]) -> Option<f32> {
    let [cv] = trim_ws(values) else {
        return None;
    };
    match cv.as_token()? {
        Token::Number { value, .. } if value.is_finite() => Some(*value as f32),
        Token::Percentage(p) if p.is_finite() => Some(*p as f32 / 100.0),
        _ => None,
    }
}

fn compile_transform_origin(
    values: &[ComponentValue],
    span: Span,
    allow_z: bool,
) -> Result<Vec<StyleOp>, CssDiag> {
    let trimmed = trim_ws(values);
    if let [cv] = trimmed
        && cv.as_ident().is_some_and(|id| {
            id.eq_ignore_ascii_case("initial") || id.eq_ignore_ascii_case("unset")
        })
    {
        return Ok(vec![if allow_z {
            StyleOp::TransformOrigin(None)
        } else {
            StyleOp::PerspectiveOrigin(None)
        }]);
    }
    let origin = parse_origin_values(trimmed, allow_z).ok_or_else(|| {
        CssDiag::error(
            span,
            DiagCode::InvalidValue,
            if allow_z {
                "invalid `transform-origin`"
            } else {
                "invalid `perspective-origin`"
            },
        )
    })?;
    Ok(vec![if allow_z {
        StyleOp::TransformOrigin(Some(origin))
    } else {
        StyleOp::PerspectiveOrigin(Some(origin))
    }])
}

fn parse_origin_values(values: &[ComponentValue], allow_z: bool) -> Option<TransformOrigin> {
    let items = split_whitespace_items(values);
    match items.as_slice() {
        [one] => {
            let pos = crate::syntax::values::parse_position(one)?;
            Some(TransformOrigin { x: pos.x, y: pos.y })
        }
        [a, b] => {
            let mut joined = Vec::with_capacity(a.len() + 1 + b.len());
            joined.extend_from_slice(a);
            joined.push(ComponentValue::Token(crate::syntax::SpannedToken::new(
                Token::Whitespace,
                Span::EMPTY,
            )));
            joined.extend_from_slice(b);
            let pos = crate::syntax::values::parse_position(&joined)?;
            Some(TransformOrigin { x: pos.x, y: pos.y })
        }
        [a, b, z] if allow_z => {
            // Optional Z offset must be a length (never a percentage per CSS Transforms 2).
            let z_spec = parse_length_spec(z)?;
            if matches!(z_spec, LengthSpec::Percent(_)) {
                return None;
            }
            let mut joined = Vec::with_capacity(a.len() + 1 + b.len());
            joined.extend_from_slice(a);
            joined.push(ComponentValue::Token(crate::syntax::SpannedToken::new(
                Token::Whitespace,
                Span::EMPTY,
            )));
            joined.extend_from_slice(b);
            let pos = crate::syntax::values::parse_position(&joined)?;
            Some(TransformOrigin { x: pos.x, y: pos.y })
        }
        _ => None,
    }
}

fn compile_transform_box(values: &[ComponentValue], span: Span) -> Result<Vec<StyleOp>, CssDiag> {
    let [cv] = trim_ws(values) else {
        return Err(CssDiag::error(
            span,
            DiagCode::InvalidValue,
            "invalid `transform-box`",
        ));
    };
    let kw = cv
        .as_ident()
        .ok_or_else(|| CssDiag::error(span, DiagCode::InvalidValue, "invalid `transform-box`"))?;
    let tb = match kw.to_ascii_lowercase().as_str() {
        "border-box" => TransformBox::BorderBox,
        "fill-box" => TransformBox::FillBox,
        "view-box" | "initial" | "unset" => TransformBox::ViewBox,
        "content-box" => TransformBox::ContentBox,
        _ => {
            return Err(CssDiag::error(
                span,
                DiagCode::InvalidValue,
                format!("unsupported `transform-box: {kw}`"),
            ));
        }
    };
    Ok(vec![StyleOp::TransformBox(tb)])
}

fn compile_perspective(
    values: &[ComponentValue],
    span: Span,
    ctx: &CompileContext,
) -> Result<Vec<StyleOp>, CssDiag> {
    let trimmed = trim_ws(values);
    if let [cv] = trimmed
        && cv.as_ident().is_some_and(|id| {
            id.eq_ignore_ascii_case("none")
                || id.eq_ignore_ascii_case("initial")
                || id.eq_ignore_ascii_case("unset")
        })
    {
        return Ok(vec![StyleOp::CssPerspective(None)]);
    }
    let px = parse_tx_len(trimmed, ctx)
        .filter(|d| *d > 1e-5)
        .ok_or_else(|| CssDiag::error(span, DiagCode::InvalidValue, "invalid `perspective`"))?;
    Ok(vec![StyleOp::CssPerspective(Some(px))])
}

fn compile_transform_style(values: &[ComponentValue], span: Span) -> Result<Vec<StyleOp>, CssDiag> {
    let [cv] = trim_ws(values) else {
        return Err(CssDiag::error(
            span,
            DiagCode::InvalidValue,
            "invalid `transform-style`",
        ));
    };
    let kw = cv
        .as_ident()
        .ok_or_else(|| CssDiag::error(span, DiagCode::InvalidValue, "invalid `transform-style`"))?;
    match kw.to_ascii_lowercase().as_str() {
        "preserve-3d" => Ok(vec![StyleOp::Preserve3d(true)]),
        "flat" | "initial" | "unset" => Ok(vec![StyleOp::Preserve3d(false)]),
        _ => Err(CssDiag::error(
            span,
            DiagCode::InvalidValue,
            format!("invalid `transform-style: {kw}`"),
        )),
    }
}

fn compile_backface_visibility(
    values: &[ComponentValue],
    span: Span,
) -> Result<Vec<StyleOp>, CssDiag> {
    let [cv] = trim_ws(values) else {
        return Err(CssDiag::error(
            span,
            DiagCode::InvalidValue,
            "invalid `backface-visibility`",
        ));
    };
    let kw = cv.as_ident().ok_or_else(|| {
        CssDiag::error(
            span,
            DiagCode::InvalidValue,
            "invalid `backface-visibility`",
        )
    })?;
    let bv = match kw.to_ascii_lowercase().as_str() {
        "visible" | "initial" | "unset" => BackfaceVisibility::Visible,
        "hidden" => BackfaceVisibility::Hidden,
        _ => {
            return Err(CssDiag::error(
                span,
                DiagCode::InvalidValue,
                format!("invalid `backface-visibility: {kw}`"),
            ));
        }
    };
    Ok(vec![StyleOp::BackfaceVisibility(bv)])
}
