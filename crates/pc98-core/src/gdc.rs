//! Minimal NEC uPD7220 Text GDC (PC-9800 Master GDC).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Ports:
//! - 0x60: status read / parameter write
//! - 0x62: data read / command write
//! - 0x68: mode flip-flop 1
//! - 0x6C: border/display control

#[derive(Debug, Clone)]
pub struct TextGdc {
    pub display_enabled: bool,
    pub cursor_enabled: bool,
    pub cursor_blink: bool,
    pub cursor_addr: u16,
    pub cursor_start: u8,
    pub cursor_end: u8,
    pub pitch: u8,
    pub mode_ff1: u8,
    pub vsync_active: bool,
    pub scroll_start: u16,
    cur_cmd: u8,
    params: [u8; 16],
    param_len: usize,
}

impl Default for TextGdc {
    fn default() -> Self {
        Self::new()
    }
}

impl TextGdc {
    pub const fn new() -> Self {
        Self {
            display_enabled: true,
            cursor_enabled: true,
            cursor_blink: true,
            cursor_addr: 0,
            cursor_start: 14,
            cursor_end: 15,
            pitch: 80,
            mode_ff1: 0x01,
            vsync_active: false,
            scroll_start: 0,
            cur_cmd: 0,
            params: [0; 16],
            param_len: 0,
        }
    }

    pub fn read_status(&self) -> u8 {
        // Bit 2 = FIFO empty (always ready), Bit 5 = VSYNC.
        let mut s = 0x04;
        if self.vsync_active {
            s |= 0x20;
        }
        s
    }

    pub fn read_data(&mut self) -> u8 {
        0
    }

    pub fn write_param(&mut self, val: u8) {
        if self.param_len < self.params.len() {
            self.params[self.param_len] = val;
            self.param_len += 1;
        }
        match self.cur_cmd {
            0x47 => {
                // PITCH
                if self.param_len >= 1 {
                    self.pitch = self.params[0].max(1);
                }
            }
            0x49 => {
                // CSRW (cursor word address, little-endian)
                if self.param_len >= 2 {
                    self.cursor_addr = (self.params[0] as u16) | ((self.params[1] as u16) << 8);
                }
            }
            0x4B => {
                // CSRFORM
                if self.param_len >= 1 {
                    self.cursor_enabled = (self.params[0] & 0x80) != 0;
                }
                if self.param_len >= 2 {
                    self.cursor_start = self.params[1] & 0x1F;
                }
                if self.param_len >= 3 {
                    self.cursor_blink = (self.params[2] & 0x02) == 0;
                    self.cursor_end = (self.params[2] >> 3) & 0x1F;
                }
            }
            0x70 => {
                // SCROLL (first partition start address)
                if self.param_len >= 2 {
                    self.scroll_start = (self.params[0] as u16) | ((self.params[1] as u16) << 8);
                }
            }
            _ => {}
        }
    }

    pub fn write_cmd(&mut self, cmd: u8) {
        self.cur_cmd = cmd;
        self.param_len = 0;
        match cmd {
            0x00 => {
                // RESET
                self.display_enabled = false;
                self.cursor_addr = 0;
                self.scroll_start = 0;
            }
            0x0C => {
                // STOP / BCTRL off
                self.display_enabled = false;
            }
            0x0D | 0x6B => {
                // START / BCTRL on
                self.display_enabled = true;
            }
            _ => {}
        }
    }

    pub fn write_mode_ff1(&mut self, val: u8) {
        let bit = ((val >> 1) & 7) as u8;
        if (val & 1) != 0 {
            self.mode_ff1 |= 1u8 << bit;
        } else {
            self.mode_ff1 &= !(1u8 << bit);
        }
    }
}
