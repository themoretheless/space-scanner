//! Shared desktop contracts for the application and native integration checks.
pub mod folder_link;
#[cfg(target_os = "macos")]
pub mod macos;

/// A screen identifier carries no user data or cleanup operations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Disk headline and what can be freed, leading into the other two.
    Home,
    Clean,
    Explore,
}
