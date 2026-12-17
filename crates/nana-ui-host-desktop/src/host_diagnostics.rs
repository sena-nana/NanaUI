//! Host-side GPU, adapter, refresh-rate, and presentation diagnostics forwarding
//! to `nana-ui-renderer`.

pub(crate) use nana_ui_renderer::__framework::{
    PresentationClock, frame_presented, poll_completions, record_adapter, record_refresh_rate,
    watch_submission, window_opened,
};
