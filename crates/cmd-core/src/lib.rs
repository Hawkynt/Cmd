//! The domain of a cmd.exe / COMMAND.COM interpreter: the expansion phases, the phase-2 parser,
//! the interpreter and the internal commands. It never touches the operating system itself; every
//! file, process and console access goes through the [`host::Host`] port.
//!
//! The behaviour is specified in `docs/SPEC.md` at the repository root.

pub mod argv;
pub mod arith;
pub mod ast;
pub mod bootsector;
pub mod clock;
pub mod codepage;
pub mod digest;
pub mod dns;
pub mod env;
pub mod expand;
pub mod help;
pub mod host;
pub mod interp;
pub mod parse;
pub mod registry;
pub mod render;
pub mod sid;
pub mod startup;
pub mod winpath;

mod applets;
mod builtins;

pub use builtins::is_builtin;
pub use env::Environment;
pub use host::Host;
pub use interp::{Dialect, Interpreter, Options};
