//! The statement cursor and node-shape brackets the graph-statement
//! families (flowchart, block, agent flow) share.

use std::marker::PhantomData;

use crate::geom::Shape;

/// What closes a shape bracket, and the shape each closer gives.
pub(crate) type Closers = &'static [(&'static str, Shape)];

/// Shape brackets, longest opener first: `A[text]`, `A((text))`, ...
pub(crate) const OPENERS: &[(&str, Closers)] = &[
    ("(((", &[(")))", Shape::DoubleCircle)]),
    ("((", &[("))", Shape::Circle)]),
    ("([", &[("])", Shape::Stadium)]),
    ("[[", &[("]]", Shape::Subroutine)]),
    ("[(", &[(")]", Shape::Cylinder)]),
    (
        "[/",
        &[("/]", Shape::LeanRight), ("\\]", Shape::TrapezoidBottom)],
    ),
    (
        "[\\",
        &[("\\]", Shape::LeanLeft), ("/]", Shape::TrapezoidTop)],
    ),
    ("{{", &[("}}", Shape::Hexagon)]),
    ("[", &[("]", Shape::Rect)]),
    ("(", &[(")", Shape::Rounded)]),
    ("{", &[("}", Shape::Diamond)]),
    (">", &[("]", Shape::Odd)]),
];

/// Whether `open` is one of the slanted or flag brackets (`[/`, `[\`, `>`),
/// which a family may leave out.
pub(crate) fn is_slanted(open: &str) -> bool {
    matches!(open, "[/" | "[\\" | ">")
}

/// Whether a link starts at the head of `r`: `--`, `-.`, `==`, and `~~`
/// where the family has invisible links.
pub(crate) fn link_ahead(r: &str, invisible: bool) -> bool {
    r.starts_with("--")
        || r.starts_with("-.")
        || r.starts_with("==")
        || (invisible && r.starts_with("~~"))
}

/// A cursor over one statement. `F` names the family whose grammar is
/// built on it, so each family adds its own methods.
pub(crate) struct Cursor<'s, F> {
    pub(crate) s: &'s str,
    pub(crate) i: usize,
    family: PhantomData<F>,
}

impl<'s, F> Cursor<'s, F> {
    pub(crate) fn new(s: &'s str) -> Self {
        Self {
            s,
            i: 0,
            family: PhantomData,
        }
    }

    pub(crate) fn rest(&self) -> &'s str {
        &self.s[self.i..]
    }

    pub(crate) fn at_end(&self) -> bool {
        self.rest().trim().is_empty()
    }

    pub(crate) fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    pub(crate) fn ws(&mut self) {
        let r = self.rest();
        self.i += r.len() - r.trim_start().len();
    }

    pub(crate) fn eat(&mut self, pat: &str) -> bool {
        if self.rest().starts_with(pat) {
            self.i += pat.len();
            true
        } else {
            false
        }
    }

    /// Text up to one of `closes`; a leading `"` quotes it.
    pub(crate) fn shape_text(&mut self, closes: &[(&str, Shape)]) -> Option<(Shape, String)> {
        let rest = self.rest();
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"')? + 1;
            let text = &rest[..=end];
            let after = rest[end + 1..].trim_start();
            for &(close, shape) in closes {
                if after.starts_with(close) {
                    self.i += rest.len() - after.len() + close.len();
                    return Some((shape, text.to_string()));
                }
            }
            return None;
        }
        let mut best: Option<(usize, &str, Shape)> = None;
        for &(close, shape) in closes {
            if let Some(pos) = rest.find(close)
                && best.is_none_or(|(b, ..)| pos < b)
            {
                best = Some((pos, close, shape));
            }
        }
        let (pos, close, shape) = best?;
        let text = rest[..pos].to_string();
        self.i += pos + close.len();
        Some((shape, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_steps_over_whitespace_and_patterns() {
        let mut cur = Cursor::<()>::new("  é[a] ");
        cur.ws();
        assert_eq!(cur.peek(), Some('é'));
        assert!(!cur.eat("["));
        assert!(cur.eat("é["));
        assert_eq!(cur.shape_text(&[("]", Shape::Rect)]).unwrap().1, "a");
        assert!(cur.at_end());
    }

    #[test]
    fn quoted_shape_text_keeps_its_quotes_and_skips_closers_inside() {
        let mut cur = Cursor::<()>::new("\"a]b\" ] tail");
        let (shape, text) = cur.shape_text(&[("]", Shape::Rect)]).unwrap();
        assert_eq!((shape, text.as_str()), (Shape::Rect, "\"a]b\""));
        assert_eq!(cur.rest(), " tail");
    }

    #[test]
    fn invisible_links_are_opt_in() {
        assert!(link_ahead("-->", false) && link_ahead("-.->", false));
        assert!(link_ahead("==>", false) && link_ahead("~~~", true));
        assert!(!link_ahead("~~~", false) && !link_ahead("-", true));
    }
}
