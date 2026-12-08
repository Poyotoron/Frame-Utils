#![forbid(unsafe_code)]

//! 設定の読み込み、安全確認、保存に共通する処理を提供する。

pub mod backup;
pub mod capability;
pub mod i18n;
pub mod paths;
pub mod preset;
pub mod safety;
pub mod schema;
pub mod settings;
pub mod traits;
pub mod vrsettings;
