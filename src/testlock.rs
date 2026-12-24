//! A lock the tests share: the ones that touch a process-wide store (`downloads::STATE`,
//! `local::STATE`) in a multi-call sequence, and the startup fixture, whose `App::new`
//! re-inits those stores. Plain `cargo test` runs tests in parallel threads, so without
//! it the fixture's init can land between another test's setup and its assertions and
//! wipe the index it is looking at.

/// Take it for a whole test (the fixture) or a whole store-using sequence.
#[cfg(test)]
pub(crate) static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());
