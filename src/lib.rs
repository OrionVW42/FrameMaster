//! FrameMaster as a library, so MasterSuite can show it in a tab. The FrameMaster program is src/main.rs.
pub mod check;
pub mod display;
pub mod games;
pub mod journal;
pub mod nvidia;
pub mod startup;
pub mod sys;
pub mod theme;
pub mod tweaks;
pub mod ui;
pub mod update;
pub mod win;

pub use ui::{App, SuiteAsk};
/// The app's logo (PNG).
pub const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");
