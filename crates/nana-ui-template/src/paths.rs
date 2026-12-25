//! Which data a template reads.

use std::fmt;

/// A place in the data a template reads: `asset.fields.episodeNumber`. The
/// template depends on everything at and below it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DataPath(Vec<String>);

impl DataPath {
    pub(crate) fn new(segments: Vec<String>) -> Self {
        Self(segments)
    }

    pub fn segments(&self) -> &[String] {
        &self.0
    }

    pub(crate) fn join(&self, segment: &str) -> Self {
        let mut segments = self.0.clone();
        segments.push(segment.to_owned());
        Self(segments)
    }
}

/// Segments joined by dots. A name that itself holds a dot stays readable
/// but ambiguous here; compare [`DataPath::segments`] instead.
impl fmt::Display for DataPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0.join("."))
    }
}

/// Sort `paths` and drop those another one already covers. A prefix sorts
/// right before everything under it, so comparing with the last one kept is
/// enough.
pub(crate) fn collapse(mut paths: Vec<DataPath>) -> Vec<DataPath> {
    paths.sort();
    let mut kept: Vec<DataPath> = Vec::with_capacity(paths.len());
    for path in paths {
        if !kept.last().is_some_and(|last| path.0.starts_with(&last.0)) {
            kept.push(path);
        }
    }
    kept
}
