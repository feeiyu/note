//! Standalone settings window and controls. Configuration persistence lives
//! in `settings`; window chrome lives in `ui`.
mod settings_window;

pub use settings_window::{
    CloseSettings, FocusSettingsSearch, OpenSettings, SettingsWindow, init, open,
};
