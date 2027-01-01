//! NEC PC-9800 machine emulation core.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! `#![no_std]` with `alloc`, depending only on `i386`.
//! Step 5 scope: 386 protected mode + 2-level paging + 5 MB extended RAM +
//! IDE HDD (`.img`/`.hdi`/`.nhd`) alongside Step 4 FDD/OPN/HLE BIOS.

#![no_std]

extern crate alloc;

pub mod beep;
pub mod bios;
pub mod bus;
pub mod demo_pegc;
pub mod demo_rom;
mod demo_step3;
pub mod fdd;
pub mod font;
pub mod gdc;
pub mod grcg;
pub mod host;
pub mod ide;
pub mod keyboard;
pub mod machine;
pub mod opn;
pub mod pegc;
pub mod pic;
pub mod pit;
pub mod render;
pub mod wire;

pub use bus::Pc98Bus;
pub use fdd::FloppyDisk;
pub use ide::{IdeController, IdeDisk};
pub use machine::Machine;
pub use pegc::Pegc;
