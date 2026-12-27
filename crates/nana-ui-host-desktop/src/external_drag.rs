//! Drags from outside the window: `winit` drag events to canonical input.
//!
//! A drag is files or data, and files win. When the source lists URIs, those
//! decide: until they arrive the drag hovers as files, and it becomes a data
//! drag if none of them names a local file.

use std::io;
use std::time::{Duration, Instant};

use nana_ui_platform::{
    DataDragInput, DataFormat, FileDragInput, InputPayload, file_uri_to_path, format_uri_list,
};
use winit::data_transfer::{DataTransferId, TypeHint, TypedData};
use winit::event::WindowEvent as WinitWindowEvent;
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, DndAction};

use crate::winit_input::WinitInputAdapter;

/// Actions a drop accepts. AppKit narrows a Control-drag from Finder to
/// Link and refuses the drop when nothing matches, so macOS takes Link too;
/// elsewhere Link would only turn Shift-drags into shortcuts.
#[cfg(target_os = "macos")]
const DROP_ACTIONS: &[DndAction] = &[DndAction::Copy, DndAction::Link];
#[cfg(not(target_os = "macos"))]
const DROP_ACTIONS: &[DndAction] = &[DndAction::Copy];

/// How long a released drag waits for content its source has not sent. Some
/// backends report nothing when a source fails to answer.
const DROP_CONTENT_TIMEOUT: Duration = Duration::from_secs(5);

/// What winit can fetch from a drag that the [`DataFormat`] contract names.
const FETCHABLE: [(DataFormat, TypeHint); 4] = [
    (DataFormat::TextUriList, TypeHint::UriList),
    (DataFormat::TextHtml, TypeHint::Html),
    (
        DataFormat::ImagePng,
        TypeHint::Image {
            extension_hint: Some("png"),
        },
    ),
    (DataFormat::TextPlain, TypeHint::Plaintext),
];

/// The platform side of an incoming drag.
pub(crate) trait DragPlatform {
    /// The fetchable formats the source offers; `None` when the platform
    /// cannot say.
    fn offered(&self, transfer: DataTransferId) -> Option<Vec<DataFormat>>;
    /// Ask for one format; its content comes with the returned serial.
    fn fetch(&self, transfer: DataTransferId, format: &DataFormat) -> Option<AsyncRequestSerial>;
    /// Tell the source whether releasing here would be taken.
    fn set_accepted(&self, transfer: DataTransferId, accepted: bool);
}

impl DragPlatform for &dyn ActiveEventLoop {
    fn offered(&self, transfer: DataTransferId) -> Option<Vec<DataFormat>> {
        let transfer = self.data_transfer(transfer).ok()?;
        Some(
            FETCHABLE
                .iter()
                .filter(|(_, hint)| transfer.has_type(hint))
                .map(|(format, _)| format.clone())
                .collect(),
        )
    }

    fn fetch(&self, transfer: DataTransferId, format: &DataFormat) -> Option<AsyncRequestSerial> {
        let (_, hint) = FETCHABLE.iter().find(|(known, _)| known == format)?;
        self.fetch_data_transfer(transfer, hint).ok()
    }

    fn set_accepted(&self, transfer: DataTransferId, accepted: bool) {
        let _ = self.set_valid_dnd_actions(transfer, if accepted { DROP_ACTIONS } else { &[] });
    }
}

/// What a data drag's hover found: whether a drop target is under it, and
/// what to fetch for it.
#[derive(Debug, Default)]
pub(crate) struct DataDragTarget {
    /// The formats the hovered target lists, empty for any; `None` without a
    /// target.
    wanted: Option<Vec<DataFormat>>,
    /// What the source was last told.
    accepted: bool,
}

/// One answer, read as the bytes [`DataFormat`] documents for `format`.
fn read_content(value: &dyn TypedData, format: &DataFormat) -> io::Result<Vec<u8>> {
    match format {
        DataFormat::TextUriList => Ok(format_uri_list(&value.try_as_uris()?).into_bytes()),
        DataFormat::TextPlain | DataFormat::TextHtml => Ok(value.try_as_string()?.into_bytes()),
        _ => value.try_as_bytes(),
    }
}

/// The content is not all here yet; another event with the serial follows.
fn is_unfinished(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Deadlock
    )
}

fn payloads(
    files: impl IntoIterator<Item = FileDragInput>,
    data: impl IntoIterator<Item = DataDragInput>,
) -> Vec<InputPayload> {
    files
        .into_iter()
        .map(InputPayload::FileDrag)
        .chain(data.into_iter().map(InputPayload::DataDrag))
        .collect()
}

impl WinitInputAdapter {
    /// Lower one native drag event to the input it stands for, in order.
    /// Route that input, then call [`Self::follow_data_drag_target`].
    pub(crate) fn handle_external_drag(
        &mut self,
        platform: &dyn DragPlatform,
        scale: f32,
        event: &WinitWindowEvent,
        now: Instant,
    ) -> Vec<InputPayload> {
        match event {
            WinitWindowEvent::DragEntered { id, position } => {
                if let Some(position) = position {
                    self.set_cursor_physical(*position, scale);
                }
                // A drag that never ended natively still owes its cancel.
                let stale = self.data_drag.end();
                self.data_drag_target = DataDragTarget::default();
                let offered = platform.offered(*id);
                let may_be_files = offered
                    .as_ref()
                    .is_none_or(|formats| formats.contains(&DataFormat::TextUriList));
                let has_content = offered.as_ref().is_some_and(|formats| !formats.is_empty());
                self.data_drag.begin(*id, offered.unwrap_or_default());
                if may_be_files {
                    platform.set_accepted(*id, true);
                    let serial = platform.fetch(*id, &DataFormat::TextUriList);
                    self.drag.begin(*id, serial);
                    let mut entered = payloads(None, stale);
                    entered.extend(payloads(self.map_file_window_event(event), None));
                    return entered;
                }
                let unfinished = self.abandon_file_drop();
                self.drag.reset();
                if !has_content {
                    return payloads(unfinished, stale);
                }
                self.data_drag.activate();
                // X11 only names the point with the first move.
                let hover = position.and_then(|_| self.hover_data(*id));
                payloads(unfinished, stale.into_iter().chain(hover))
            }
            WinitWindowEvent::DragPosition { id, position, .. } => {
                self.set_cursor_physical(*position, scale);
                if self.data_drag.is_dragging(*id) {
                    return payloads(None, self.hover_data(*id));
                }
                payloads(self.map_file_window_event(event), None)
            }
            WinitWindowEvent::DragDropped { id, .. } => {
                self.release_drag(platform, *id, event, now)
            }
            WinitWindowEvent::DragLeft { .. } => {
                if self.data_drag.is_active() {
                    return payloads(None, self.data_drag.end());
                }
                self.data_drag.reset();
                payloads(self.map_file_window_event(event), None)
            }
            WinitWindowEvent::DataTransferReceived { id, serial, value } => {
                self.receive_drag_content(*id, *serial, value.as_ref())
            }
            _ => Vec::new(),
        }
    }

    fn hover_data(&self, transfer: DataTransferId) -> Option<DataDragInput> {
        self.data_drag
            .hover(transfer, self.pointer.cursor, self.drag_modifiers())
    }

    fn fetch_data(
        &mut self,
        platform: &dyn DragPlatform,
        id: DataTransferId,
        wanted: &[DataFormat],
    ) {
        for format in self.data_drag.missing(wanted) {
            if let Some(serial) = platform.fetch(id, &format) {
                self.data_drag.expect(serial, format);
            }
        }
    }

    fn release_drag(
        &mut self,
        platform: &dyn DragPlatform,
        id: DataTransferId,
        event: &WinitWindowEvent,
        now: Instant,
    ) -> Vec<InputPayload> {
        let cursor = self.pointer.cursor;
        let modifiers = self.drag_modifiers();
        if self.data_drag.is_dragging(id) {
            if let Some(wanted) = self.data_drag_target.wanted.take() {
                self.fetch_data(platform, id, &wanted);
            }
            self.drop_deadline = Some(now + DROP_CONTENT_TIMEOUT);
            return payloads(None, self.data_drag.release(cursor, modifiers));
        }
        if self.drag.has_pending_paths() {
            self.data_drag.reset();
            return payloads(self.map_file_window_event(event), None);
        }
        let Some(serial) = platform.fetch(id, &DataFormat::TextUriList) else {
            self.data_drag.reset();
            return payloads(self.map_file_window_event(event), None);
        };
        self.drag.wait_for_drop_data(id, serial, modifiers);
        self.drop_deadline = Some(now + DROP_CONTENT_TIMEOUT);
        // Released before the URIs said whether these are files. The rest can
        // only be asked for now, so ask in case they are not.
        self.data_drag.expect(serial, DataFormat::TextUriList);
        self.fetch_data(platform, id, &[]);
        self.data_drag.release(cursor, modifiers);
        Vec::new()
    }

    fn receive_drag_content(
        &mut self,
        id: DataTransferId,
        serial: AsyncRequestSerial,
        value: &dyn TypedData,
    ) -> Vec<InputPayload> {
        if self.drag.accepts_serial(id, serial) {
            return match value.try_as_uris() {
                Ok(uris) => {
                    let paths: Vec<std::path::PathBuf> = uris
                        .iter()
                        .filter_map(|uri| file_uri_to_path(uri))
                        .collect();
                    let has_other_content = self
                        .data_drag
                        .offered()
                        .iter()
                        .any(|format| *format != DataFormat::TextUriList);
                    if paths.is_empty() && (!uris.is_empty() || has_other_content) {
                        self.continue_as_data(id, serial, &uris)
                    } else {
                        let skipped = uris.len() - paths.len();
                        if skipped > 0 {
                            nana_diagnostics::event!(
                                nana_diagnostics::framework::window::DRAG_URIS_SKIPPED,
                                skipped = skipped as u64,
                                files = paths.len() as u64
                            );
                        }
                        self.data_drag.reset();
                        let modifiers = self.drag_modifiers();
                        payloads(
                            self.drag
                                .ingest_paths(id, paths, self.pointer.cursor, modifiers),
                            None,
                        )
                    }
                }
                Err(error) if is_unfinished(&error) => Vec::new(),
                // A hovering drag asks again on release; a release waiting on
                // these paths would otherwise never end.
                Err(_) if self.data_drag.is_released() => self.continue_as_data(id, serial, &[]),
                Err(_) => Vec::new(),
            };
        }
        let Some(format) = self.data_drag.format_of(id, serial) else {
            return Vec::new();
        };
        let bytes = match read_content(value, format) {
            Ok(bytes) => Some(bytes),
            Err(error) if is_unfinished(&error) => return Vec::new(),
            Err(_) => None,
        };
        payloads(None, self.data_drag.receive(serial, bytes))
    }

    /// None of the URIs names a local file: end the file drag and go on with
    /// them and what else is offered. Empty when they could not be read.
    fn continue_as_data(
        &mut self,
        id: DataTransferId,
        serial: AsyncRequestSerial,
        uris: &[String],
    ) -> Vec<InputPayload> {
        let uris = (!uris.is_empty()).then(|| format_uri_list(uris).into_bytes());
        if self.data_drag.is_released() {
            let cancelled = self.drag.abandon_drop(id);
            return payloads(cancelled, self.data_drag.receive(serial, uris));
        }
        let cancelled = self.drag.on_left();
        match uris {
            Some(uris) => self.data_drag.store(DataFormat::TextUriList, uris),
            None => self.data_drag.withdraw(&DataFormat::TextUriList),
        }
        self.data_drag.activate();
        // The file drag had the source told it is accepted.
        self.data_drag_target.accepted = true;
        payloads(Some(cancelled), self.hover_data(id))
    }

    /// After routing a data drag's hover: tell the source whether the drop
    /// would be taken here and fetch what the target wants. `wanted` is what
    /// the hovered target lists, `None` without one.
    ///
    /// `event` is what the hover came from. Content is not asked for while an
    /// answer is being delivered: winit's X11 backend would then request the
    /// first format twice and hand its content out under the second.
    pub(crate) fn follow_data_drag_target(
        &mut self,
        platform: &dyn DragPlatform,
        event: &WinitWindowEvent,
        wanted: Option<Vec<DataFormat>>,
    ) {
        let (id, may_fetch) = match event {
            WinitWindowEvent::DragEntered { id, .. }
            | WinitWindowEvent::DragPosition { id, .. } => (*id, true),
            WinitWindowEvent::DataTransferReceived { id, .. } => (*id, false),
            _ => return,
        };
        if !self.data_drag.is_dragging(id) {
            return;
        }
        let accepted = wanted.is_some();
        if self.data_drag_target.accepted != accepted {
            self.data_drag_target.accepted = accepted;
            platform.set_accepted(id, accepted);
        }
        if may_fetch && let Some(wanted) = &wanted {
            self.fetch_data(platform, id, wanted);
        }
        self.data_drag_target.wanted = wanted;
    }

    /// When [`Self::expire_drop`] is due, while a release waits for content.
    pub(crate) fn drop_deadline(&self) -> Option<Instant> {
        (self.drag.drop_waiting_for_data || self.data_drag.is_released())
            .then_some(self.drop_deadline)
            .flatten()
    }

    /// End a release whose content did not all come in time: whatever did
    /// arrive is dropped, and a drag without any is cancelled.
    pub(crate) fn expire_drop(&mut self, now: Instant) -> Vec<InputPayload> {
        if self.drop_deadline().is_none_or(|deadline| now < deadline) {
            return Vec::new();
        }
        payloads(self.abandon_file_drop(), self.data_drag.finish())
    }

    /// End a file release still waiting for its paths, if there is one.
    fn abandon_file_drop(&mut self) -> Option<FileDragInput> {
        self.drag
            .pending_dnd
            .and_then(|transfer| self.drag.abandon_drop(transfer))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    use nana_ui_platform::FileDragKind;
    use winit::data_transfer::TransferType;
    use winit::dpi::PhysicalPosition;

    use super::*;

    const ID: DataTransferId = DataTransferId::from_raw(9);
    const URIS: DataFormat = DataFormat::TextUriList;
    const HTML: DataFormat = DataFormat::TextHtml;
    const PNG: DataFormat = DataFormat::ImagePng;
    const TEXT: DataFormat = DataFormat::TextPlain;

    /// A source offering fixed formats that answers when the test says so.
    #[derive(Default)]
    struct Source {
        offers: Vec<DataFormat>,
        fetched: RefCell<Vec<(DataFormat, AsyncRequestSerial)>>,
        accepted: Cell<bool>,
    }

    impl Source {
        fn offering(offers: &[DataFormat]) -> Self {
            Self {
                offers: offers.to_vec(),
                ..Self::default()
            }
        }

        fn requests(&self) -> Vec<DataFormat> {
            let fetched = self.fetched.borrow();
            fetched.iter().map(|(format, _)| format.clone()).collect()
        }

        /// The event answering the latest request for `format`.
        fn answer(
            &self,
            format: DataFormat,
            content: Result<&str, io::ErrorKind>,
        ) -> WinitWindowEvent {
            let fetched = self.fetched.borrow();
            let (_, serial) = fetched
                .iter()
                .rfind(|(asked, _)| *asked == format)
                .expect("the format was requested");
            WinitWindowEvent::DataTransferReceived {
                id: ID,
                serial: *serial,
                value: Arc::new(Content(content.map(str::to_owned))),
            }
        }
    }

    impl DragPlatform for Source {
        fn offered(&self, _: DataTransferId) -> Option<Vec<DataFormat>> {
            Some(self.offers.clone())
        }

        fn fetch(&self, _: DataTransferId, format: &DataFormat) -> Option<AsyncRequestSerial> {
            let serial = AsyncRequestSerial::get();
            self.fetched.borrow_mut().push((format.clone(), serial));
            Some(serial)
        }

        fn set_accepted(&self, _: DataTransferId, accepted: bool) {
            self.accepted.set(accepted);
        }
    }

    #[derive(Debug)]
    struct Content(Result<String, io::ErrorKind>);

    impl TypedData for Content {
        fn type_(&self) -> &dyn TransferType {
            &TypeHint::Plaintext
        }

        fn try_read(&self) -> Option<Box<dyn io::BufRead>> {
            let content = self.0.clone().ok()?;
            Some(Box::new(io::Cursor::new(content.into_bytes())))
        }

        fn try_as_uris(&self) -> io::Result<Vec<String>> {
            Ok(self.try_as_string()?.lines().map(str::to_owned).collect())
        }

        fn try_as_string(&self) -> io::Result<String> {
            self.0.clone().map_err(io::Error::from)
        }
    }

    /// One window under a drag, with a target that wants `wanted` everywhere.
    struct Window<'a> {
        adapter: WinitInputAdapter,
        source: &'a Source,
        wanted: Option<Vec<DataFormat>>,
        now: Instant,
    }

    impl<'a> Window<'a> {
        fn new(source: &'a Source, wanted: Option<&[DataFormat]>) -> Self {
            Self {
                adapter: WinitInputAdapter::default(),
                source,
                wanted: wanted.map(<[_]>::to_vec),
                now: Instant::now(),
            }
        }

        fn send(&mut self, event: WinitWindowEvent) -> Vec<InputPayload> {
            let inputs = self
                .adapter
                .handle_external_drag(self.source, 1.0, &event, self.now);
            self.adapter
                .follow_data_drag_target(self.source, &event, self.wanted.clone());
            inputs
        }

        fn enter(&mut self) -> Vec<InputPayload> {
            self.send(WinitWindowEvent::DragEntered {
                id: ID,
                position: Some(PhysicalPosition::new(5.0, 6.0)),
            })
        }

        fn release(&mut self) -> Vec<InputPayload> {
            self.send(WinitWindowEvent::DragDropped {
                id: ID,
                proposed_action: None,
            })
        }
    }

    fn file_kinds(inputs: &[InputPayload]) -> Vec<FileDragKind> {
        inputs
            .iter()
            .map(|input| match input {
                InputPayload::FileDrag(drag) => drag.kind,
                other => panic!("not a file drag: {other:?}"),
            })
            .collect()
    }

    fn data(inputs: Vec<InputPayload>) -> DataDragInput {
        let [InputPayload::DataDrag(drag)] = <[_; 1]>::try_from(inputs).expect("one input") else {
            panic!("not a data drag");
        };
        drag
    }

    #[test]
    fn a_dragged_picture_drops_everything_its_target_asked_for() {
        let source = Source::offering(&[HTML, PNG, TEXT]);
        let mut window = Window::new(&source, Some(&[HTML, PNG]));
        let hover = data(window.enter());
        assert_eq!(hover.kind, FileDragKind::Hover);
        assert_eq!(hover.transfer.formats(), [HTML, PNG, TEXT]);
        assert!(source.accepted.get());
        assert_eq!(source.requests(), [HTML, PNG], "only what the target lists");

        assert!(window.send(source.answer(PNG, Ok("png"))).is_empty());
        assert!(window.release().is_empty(), "the markup is still out");
        let unfinished = source.answer(HTML, Err(io::ErrorKind::WouldBlock));
        assert!(window.send(unfinished).is_empty());
        let drop = data(window.send(source.answer(HTML, Ok("<img>"))));
        assert_eq!(drop.kind, FileDragKind::Drop);
        assert_eq!(drop.position, Some((5.0, 6.0)));
        assert_eq!(drop.transfer.read_html().unwrap().as_deref(), Some("<img>"));
        assert_eq!(
            drop.transfer.read_png().unwrap().as_deref(),
            Some(&b"png"[..])
        );
        assert_eq!(window.adapter.drop_deadline(), None);
    }

    #[test]
    fn a_source_that_goes_silent_ends_the_drop_with_what_came() {
        let source = Source::offering(&[HTML, TEXT]);
        let mut window = Window::new(&source, Some(&[]));
        window.enter();
        window.send(source.answer(TEXT, Ok("https://nana.example")));
        assert!(window.release().is_empty());
        let now = window.now;
        assert!(window.adapter.expire_drop(now).is_empty());
        let deadline = window.adapter.drop_deadline().expect("a bounded wait");
        let drop = data(window.adapter.expire_drop(deadline));
        assert_eq!(drop.kind, FileDragKind::Drop);
        assert_eq!(drop.transfer.formats(), [TEXT]);
        assert!(window.send(source.answer(HTML, Ok("late"))).is_empty());
        assert_eq!(window.adapter.drop_deadline(), None);
    }

    #[test]
    fn a_drag_nothing_wants_is_refused_and_fetches_nothing() {
        let source = Source::offering(&[HTML]);
        let mut window = Window::new(&source, None);
        assert_eq!(data(window.enter()).kind, FileDragKind::Hover);
        assert!(!source.accepted.get());
        assert!(source.requests().is_empty());
        let left = data(window.send(WinitWindowEvent::DragLeft { id: ID }));
        assert_eq!(left, DataDragInput::cancel());

        let foreign = Source::offering(&[]);
        assert!(Window::new(&foreign, Some(&[])).enter().is_empty());
    }

    #[test]
    fn files_win_over_anything_else_the_source_offers() {
        let source = Source::offering(&[URIS, TEXT]);
        let mut window = Window::new(&source, Some(&[TEXT]));
        assert_eq!(file_kinds(&window.enter()), [FileDragKind::Hover]);
        assert_eq!(source.requests(), [URIS]);
        assert!(source.accepted.get());
        let hover = window.send(source.answer(URIS, Ok("file:///tmp/a.png")));
        assert_eq!(file_kinds(&hover), [FileDragKind::Hover]);
        let drop = window.release();
        assert_eq!(file_kinds(&drop), [FileDragKind::Drop]);
        assert_eq!(source.requests(), [URIS], "nothing else is asked for");
    }

    #[test]
    fn files_on_a_share_drop_with_the_local_ones_where_they_have_a_path() {
        let source = Source::offering(&[URIS]);
        let mut window = Window::new(&source, Some(&[]));
        window.enter();
        window.send(source.answer(
            URIS,
            Ok("file:///tmp/a.png\nfile://nas/%E7%B4%A0%E6%9D%90/b.png"),
        ));
        let drop = window.release();
        let [InputPayload::FileDrag(drop)] = &drop[..] else {
            panic!("files, not links: {drop:?}");
        };
        let mut expected = vec![std::path::PathBuf::from("/tmp/a.png")];
        if cfg!(windows) {
            expected.push(r"\\nas\素材\b.png".into());
        }
        assert_eq!(drop.paths, expected);
    }

    #[test]
    fn links_turn_a_file_drag_into_a_data_drag() {
        let source = Source::offering(&[URIS, HTML]);
        let mut window = Window::new(&source, Some(&[URIS, HTML]));
        window.enter();
        let turned = window.send(source.answer(URIS, Ok("https://nana.example/a.png")));
        let [InputPayload::FileDrag(ended), InputPayload::DataDrag(hover)] = &turned[..] else {
            panic!("the file hover ends before the data hover: {turned:?}");
        };
        assert_eq!(ended.kind, FileDragKind::Cancel);
        assert_eq!(hover.kind, FileDragKind::Hover);
        assert_eq!(source.requests(), [URIS], "not while an answer is handled");

        assert!(window.release().is_empty());
        assert_eq!(source.requests(), [URIS, HTML]);
        // Nothing but the links is still a drop.
        let refused = source.answer(HTML, Err(io::ErrorKind::InvalidData));
        let drop = data(window.send(refused));
        assert_eq!(
            drop.transfer.read_uri_list().unwrap().unwrap(),
            ["https://nana.example/a.png"]
        );
    }

    #[test]
    fn a_release_before_the_uris_are_known_ends_as_files_or_as_data() {
        let source = Source::offering(&[URIS, HTML]);
        let mut window = Window::new(&source, Some(&[HTML]));
        window.enter();
        assert!(window.release().is_empty());
        assert!(window.send(source.answer(HTML, Ok("<a>"))).is_empty());
        let drop = window.send(source.answer(URIS, Ok("file:///tmp/a.png")));
        assert_eq!(file_kinds(&drop), [FileDragKind::Drop]);
        assert_eq!(window.adapter.drop_deadline(), None);

        let mut window = Window::new(&source, Some(&[HTML]));
        window.enter();
        window.release();
        window.send(source.answer(HTML, Ok("<a>")));
        let drop = window.send(source.answer(URIS, Ok("https://nana.example")));
        let [
            InputPayload::FileDrag(ended),
            InputPayload::DataDrag(dropped),
        ] = &drop[..]
        else {
            panic!("the file drag ends before the data drops: {drop:?}");
        };
        assert_eq!(ended.kind, FileDragKind::Cancel);
        assert_eq!(dropped.transfer.formats(), [HTML, URIS]);
    }

    #[test]
    fn a_file_release_nobody_answers_is_cancelled_in_time() {
        let source = Source::offering(&[URIS]);
        let mut window = Window::new(&source, Some(&[]));
        window.enter();
        assert!(window.release().is_empty());
        let deadline = window.adapter.drop_deadline().expect("a bounded wait");
        let ended = window.adapter.expire_drop(deadline);
        assert_eq!(file_kinds(&ended), [FileDragKind::Cancel]);

        // A drag of something else that comes first ends it too.
        window.enter();
        window.release();
        let data = Source::offering(&[HTML]);
        window.source = &data;
        let entered = window.enter();
        let [InputPayload::FileDrag(ended), InputPayload::DataDrag(hover)] = &entered[..] else {
            panic!("the release ends before the next drag: {entered:?}");
        };
        assert_eq!(ended.kind, FileDragKind::Cancel);
        assert_eq!(hover.kind, FileDragKind::Hover);
    }
}
