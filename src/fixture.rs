//! The values unit tests use for examples, one for each part a value plays, so every test reads the same and a
//! value changes in one place. Addresses use the domains RFC 2606 reserves for examples.

/// An app a test drives, its name holding a space as many app names do.
pub const APP: &str = "Example App";
/// A second app, apart from [`APP`].
pub const OTHER_APP: &str = "Other App";
/// A window title of [`APP`]'s, naming the document it shows.
pub const WINDOW: &str = "project - Example App";
/// A program a tape waits for.
pub const PROGRAM: &str = "tool";
/// A repository a tape clones.
pub const REPOSITORY: &str = "https://example.com/project.git";
/// A speed-up's label.
pub const LABEL: &str = "Installing";
/// A chapter title.
pub const CHAPTER: &str = "1/3 · Getting started";
/// A comment in the bar.
pub const COMMENT: &str = "Each step shows here";
