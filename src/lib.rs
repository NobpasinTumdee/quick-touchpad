//! Quick Touchpad — ใช้มือถือเป็น touchpad ของ PC ผ่านหน้าเว็บ
//!
//! แผนผังโมดูลอยู่ใน `CLAUDE.md` ส่วน binary อยู่ที่ `src/main.rs`
//! (แยกเป็น lib เพื่อให้ integration test ใน `tests/` เรียกใช้ได้)

pub mod audio;
pub mod autostart;
pub mod client;
pub mod config;
pub mod control;
pub mod crypto;
pub mod dpapi;
pub mod elevation;
pub mod gui;
pub mod i18n;
pub mod input;
pub mod instance;
pub mod keys;
pub mod netinfo;
pub mod pairing;
pub mod protocol;
#[cfg(windows)]
pub mod reg;
pub mod server;
pub mod state;
pub mod store;
#[cfg(windows)]
pub mod tray;
pub mod update;
#[cfg(windows)]
pub mod win;
pub mod winproc;
