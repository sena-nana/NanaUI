//! The JS engine of `nana-ui-script`, for its two sides: an application runs
//! scripts with it, and `nana-ui-script-build` compiles them for the very same
//! engine. Both take from here what JS and Rust agree on, too.

mod engine;
pub mod protocol;
mod value;

pub use engine::{Code, Engine, Entry, compile, json};
pub use value::Value;
