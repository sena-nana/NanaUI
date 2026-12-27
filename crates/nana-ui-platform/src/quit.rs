//! The system asking the application to quit.

/// Who the system is asking for.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuitReason {
    /// The user quits the application: ⌘Q, the application menu, the Dock,
    /// or another application on the user's behalf. The user is there and
    /// time is not limited, so the program may ask before it answers.
    User,
    /// The user's session ends: logging out, restarting or shutting down.
    /// The system waits a few seconds, and nobody may be there to answer.
    SessionEnd,
}

/// The program's answer to a quit request.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuitReply {
    /// Quit now. The host exits as for `RuntimeProgramUpdate::exit`.
    Proceed,
    /// Work is still being finished. The host keeps the system waiting and
    /// asks again after every turn, until the program exits, answers
    /// otherwise, or the system calls the request off.
    Later {
        /// Shown to the user by a system that names what it waits for
        /// (Windows), in the application's language.
        reason: String,
    },
    /// Do not quit. When the session was ending, this calls that off where
    /// the system lets an application do so.
    Cancel {
        /// As for [`Self::Later`].
        reason: String,
    },
}
