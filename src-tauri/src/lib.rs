pub mod backup;
#[cfg(windows)]
pub mod platform;
pub mod store;

#[cfg(all(windows, any(feature = "desktop", feature = "account-preview", feature = "native-ui")))]
mod desktop;
#[cfg(all(windows, feature = "account-preview"))]
pub use desktop::AccountPreview;
#[cfg(all(windows, feature = "native-ui"))]
pub use desktop::NativeDesktop;
#[cfg(all(windows, feature = "desktop"))]
pub use desktop::run;
