//! Adaptador de Linux.
//!
//! O ambiente decide o caminho: em uma sessão Wayland só o compositor captura e aplica entrada,
//! pelos portais; em um servidor X11 de verdade, o próprio servidor faz isso. Nada aqui usa
//! `uinput`, `evdev` direto, administrador ou grupos especiais.

#![forbid(unsafe_code)]

pub mod axes;
pub mod barrier;
pub mod consumption;
pub mod detect;
pub mod engage;
pub mod pressed;
pub mod relay;
pub mod units;

#[cfg(target_os = "linux")]
mod bus;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod session;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod worker;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub use linux::{open, run};
