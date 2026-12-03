pub mod backup;
#[cfg(windows)]
pub mod platform;
pub mod store;

#[cfg(all(windows, feature = "desktop"))]
mod desktop;
#[cfg(all(windows, feature = "desktop"))]
pub use desktop::run;
