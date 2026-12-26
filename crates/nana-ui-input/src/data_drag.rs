//! Staging of a platform drag whose content is not files.
//!
//! A source offers several formats and hands each over in its own time, if at
//! all. The host asks for the ones the hovered target wants while the drag is
//! still over the window; the drop is delivered once every answer is in, or
//! when the host gives up on the ones still out.

use std::sync::Arc;

use nana_ui_core::{
    DataFormat, DataTransfer, FileDragKind, TransferCachePolicy, TransferError, TransferOrigin,
};

use crate::{DataDragInput, InputModifiers};

/// One window's data drag. `T` names the platform transfer, `S` one request
/// for one of its formats.
#[derive(Debug)]
pub struct DataDragTracker<T = u64, S = u64> {
    /// The drag this holds, and whether it is known to carry no files. Until
    /// then the formats are only held ready.
    drag: Option<(T, bool)>,
    offered: Vec<DataFormat>,
    /// Lists `offered` with no bytes behind it, shared by every hover.
    offer: DataTransfer,
    /// Every request made for this drag, so no format is asked for twice, and
    /// whether its answer is still out.
    requests: Vec<(S, DataFormat, bool)>,
    arrived: DataTransfer,
    /// Where and with which keys the content was released.
    released: Option<((f32, f32), InputModifiers)>,
}

impl<T, S> Default for DataDragTracker<T, S> {
    fn default() -> Self {
        Self {
            drag: None,
            offered: Vec::new(),
            offer: DataTransfer::external(),
            requests: Vec::new(),
            arrived: DataTransfer::external(),
            released: None,
        }
    }
}

impl<T: Copy + Eq, S: Copy + Eq> DataDragTracker<T, S> {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Hold the formats `transfer` offers. It may still turn out to carry
    /// files; [`Self::activate`] once it is known not to.
    pub fn begin(&mut self, transfer: T, offered: Vec<DataFormat>) {
        self.reset();
        self.offer = offer_of(&offered);
        self.offered = offered;
        self.drag = Some((transfer, false));
    }

    /// The drag carries no files: it hovers and drops as data from here on.
    pub fn activate(&mut self) {
        if let Some((_, active)) = &mut self.drag {
            *active = true;
        }
    }

    /// Whether `transfer` is a data drag that has not been released.
    pub fn is_dragging(&self, transfer: T) -> bool {
        self.drag == Some((transfer, true)) && self.released.is_none()
    }

    /// Whether a data drag was announced and not yet ended.
    pub fn is_active(&self) -> bool {
        matches!(self.drag, Some((_, true)))
    }

    /// Whether the content was released and some of it is still to come.
    pub fn is_released(&self) -> bool {
        self.released.is_some()
    }

    pub fn offered(&self) -> &[DataFormat] {
        &self.offered
    }

    /// The offered formats among `wanted` that were not asked for yet; an
    /// empty `wanted` takes everything offered.
    pub fn missing(&self, wanted: &[DataFormat]) -> Vec<DataFormat> {
        self.offered
            .iter()
            .filter(|format| wanted.is_empty() || wanted.contains(format))
            .filter(|format| !self.arrived.has_format(format))
            .filter(|format| !self.requests.iter().any(|(_, asked, _)| asked == *format))
            .cloned()
            .collect()
    }

    /// `serial` was requested for `format`. A repeated request replaces the
    /// earlier one, whose answer is then ignored.
    pub fn expect(&mut self, serial: S, format: DataFormat) {
        self.requests.retain(|(_, asked, _)| *asked != format);
        self.requests.push((serial, format, true));
    }

    /// The format an answer to `serial` holds, while it is still out.
    pub fn format_of(&self, transfer: T, serial: S) -> Option<&DataFormat> {
        self.drag.filter(|(current, _)| *current == transfer)?;
        self.requests
            .iter()
            .find(|(asked, _, out)| *asked == serial && *out)
            .map(|(_, format, _)| format)
    }

    /// Store content the host has without a request of its own. Over the
    /// transfer's limit, the drop goes on without this format.
    pub fn store(&mut self, format: DataFormat, bytes: Vec<u8>) {
        if !self.offered.contains(&format) {
            self.offered.push(format.clone());
            self.offer = offer_of(&self.offered);
        }
        let size = bytes.len();
        if self.arrived.set_bytes(format, bytes).is_err() {
            nana_diagnostics::event!(
                nana_diagnostics::framework::runtime::DRAG_CONTENT_TOO_LARGE,
                bytes = size as u64,
                max_bytes = self.arrived.max_bytes() as u64
            );
        }
    }

    /// `format` turned out to hold nothing.
    pub fn withdraw(&mut self, format: &DataFormat) {
        self.offered.retain(|offered| offered != format);
        self.offer = offer_of(&self.offered);
    }

    /// An answer came: its bytes, or `None` when the format could not be read.
    /// Returns the drop when it was the last one a release waited for.
    pub fn receive(&mut self, serial: S, bytes: Option<Vec<u8>>) -> Option<DataDragInput> {
        let request = self
            .requests
            .iter_mut()
            .find(|(asked, _, out)| *asked == serial && *out)?;
        request.2 = false;
        let format = request.1.clone();
        if let Some(bytes) = bytes {
            self.store(format, bytes);
        }
        self.finish_if_complete()
    }

    pub fn hover(
        &self,
        transfer: T,
        cursor: (f32, f32),
        modifiers: InputModifiers,
    ) -> Option<DataDragInput> {
        self.is_dragging(transfer).then(|| DataDragInput {
            kind: FileDragKind::Hover,
            transfer: self.offer.clone(),
            position: Some(cursor),
            modifiers,
        })
    }

    /// The content was released at `cursor`. Returns the drop unless answers
    /// are still out.
    pub fn release(
        &mut self,
        cursor: (f32, f32),
        modifiers: InputModifiers,
    ) -> Option<DataDragInput> {
        self.drag?;
        self.released = Some((cursor, modifiers));
        self.finish_if_complete()
    }

    fn finish_if_complete(&mut self) -> Option<DataDragInput> {
        if self.requests.iter().any(|(_, _, out)| *out) {
            return None;
        }
        self.finish()
    }

    /// End a released drag with what arrived: the drop, or, when nothing did,
    /// the cancel a hover is owed. Later answers are ignored.
    pub fn finish(&mut self) -> Option<DataDragInput> {
        let (position, modifiers) = self.released?;
        if self.arrived.is_empty() {
            return self.end();
        }
        let transfer = std::mem::replace(&mut self.arrived, DataTransfer::external());
        self.reset();
        Some(DataDragInput {
            kind: FileDragKind::Drop,
            transfer,
            position: Some(position),
            modifiers,
        })
    }

    /// The drag left, or another one took its place. Returns the cancel owed
    /// to whatever heard of it.
    pub fn end(&mut self) -> Option<DataDragInput> {
        let announced = self.is_active();
        self.reset();
        announced.then(DataDragInput::cancel)
    }
}

/// A transfer that names `formats` and refuses to produce them.
fn offer_of(formats: &[DataFormat]) -> DataTransfer {
    let mut offer = DataTransfer::new(TransferOrigin::External);
    for format in formats {
        offer.set_lazy_fn(
            format.clone(),
            None,
            TransferCachePolicy::NeverCache,
            |_| {
                Err(TransferError::ProviderFailed(Arc::from(
                    "the content of a drag can be read once it is dropped",
                )))
            },
        );
    }
    offer
}

#[cfg(test)]
mod tests {
    use super::*;

    const HTML: DataFormat = DataFormat::TextHtml;
    const PNG: DataFormat = DataFormat::ImagePng;
    const TEXT: DataFormat = DataFormat::TextPlain;

    fn dragging(offered: &[DataFormat]) -> DataDragTracker {
        let mut drag = DataDragTracker::default();
        drag.begin(1, offered.to_vec());
        drag.activate();
        drag
    }

    #[test]
    fn a_hover_lists_what_is_offered_without_its_bytes() {
        let drag = dragging(&[HTML, PNG]);
        let hover = drag
            .hover(1, (3.0, 4.0), InputModifiers::default())
            .unwrap();
        assert_eq!(hover.kind, FileDragKind::Hover);
        assert_eq!(hover.transfer.formats(), [HTML, PNG]);
        assert!(hover.transfer.read_html().is_err());
        assert_eq!(
            Some(hover),
            drag.hover(1, (3.0, 4.0), InputModifiers::default())
        );
        assert!(
            drag.hover(2, (3.0, 4.0), InputModifiers::default())
                .is_none()
        );
    }

    #[test]
    fn a_drop_waits_for_every_request_and_outlives_one_that_fails() {
        let mut drag = dragging(&[HTML, PNG, TEXT]);
        assert_eq!(drag.missing(&[PNG, HTML]), [HTML, PNG]);
        drag.expect(10, HTML);
        drag.expect(11, PNG);
        assert_eq!(drag.missing(&[]), [TEXT], "nothing is asked for twice");

        assert!(drag.receive(11, Some(b"png".to_vec())).is_none());
        let held = InputModifiers::from_flags(true, false, false, false);
        assert!(drag.release((8.0, 9.0), held).is_none());
        assert!(!drag.is_dragging(1));
        assert!(drag.receive(99, Some(vec![1])).is_none(), "not ours");
        let drop = drag.receive(10, None).expect("the last answer ends it");
        assert_eq!(drop.kind, FileDragKind::Drop);
        assert_eq!(drop.transfer.formats(), [PNG]);
        assert_eq!(
            drop.transfer.read_png().unwrap().as_deref(),
            Some(&b"png"[..])
        );
        assert_eq!((drop.position, drop.modifiers), (Some((8.0, 9.0)), held));
        assert!(!drag.is_active());
        assert!(drag.receive(10, Some(vec![1])).is_none());
    }

    #[test]
    fn giving_up_on_a_silent_source_drops_what_came_or_cancels() {
        let mut drag = dragging(&[HTML, TEXT]);
        drag.expect(1, HTML);
        drag.expect(2, TEXT);
        assert!(drag.finish().is_none(), "nothing was released yet");
        drag.receive(2, Some(b"https://nana.example/a.png".to_vec()));
        drag.release((0.0, 0.0), InputModifiers::default());
        let drop = drag.finish().expect("what came");
        assert_eq!(drop.transfer.formats(), [TEXT]);

        let mut silent = dragging(&[HTML]);
        silent.expect(1, HTML);
        silent.release((0.0, 0.0), InputModifiers::default());
        assert_eq!(silent.finish(), Some(DataDragInput::cancel()));
    }

    #[test]
    fn content_over_the_transfer_limit_is_left_out() {
        let mut drag = dragging(&[HTML, TEXT]);
        drag.arrived = DataTransfer::external().with_max_bytes(4);
        drag.expect(1, HTML);
        drag.expect(2, TEXT);
        drag.receive(1, Some(vec![b'a'; 5]));
        drag.receive(2, Some(vec![b'a'; 4]));
        let drop = drag
            .release((0.0, 0.0), InputModifiers::default())
            .expect("complete");
        assert_eq!(drop.transfer.formats(), [TEXT]);
    }

    #[test]
    fn only_an_announced_drag_owes_a_cancel() {
        let mut drag = DataDragTracker::<u64, u64>::default();
        drag.begin(1, vec![TEXT]);
        assert!(drag.end().is_none());
        assert_eq!(dragging(&[TEXT]).end(), Some(DataDragInput::cancel()));
    }
}
