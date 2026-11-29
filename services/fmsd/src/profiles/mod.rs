//! The Open Utility Stack's documents as FMS speaks them in the DSO role: the flexibility
//! market (`flex-*@1`) with the grid operator's market loop, `flex-register@1` and
//! `erasure@1`. They live in fmsd because no published crate knows the stack. The modules
//! return documents; the event catalogue (`review/events.rs`) builds the envelopes.

pub(crate) mod erasure;
pub(crate) mod flex;
pub(crate) mod profile;
pub(crate) mod register;

#[cfg(test)]
mod tests;
