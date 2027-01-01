//! Minimal PC-9801 8251A keyboard USART (ports 0x41 data, 0x43 status/cmd).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::collections::VecDeque;

#[derive(Debug, Clone, Default)]
pub struct Keyboard {
    fifo: VecDeque<u8>,
    last_byte: u8,
}

impl Keyboard {
    pub fn new() -> Self {
        Self {
            fifo: VecDeque::new(),
            last_byte: 0,
        }
    }

    /// Enqueue a PC-98 scan code (bit 7 = 0 make / 1 break).
    /// Returns `true` when IRQ1 should be raised.
    pub fn push_key(&mut self, code: u8, pressed: bool) -> bool {
        let byte = if pressed { code & 0x7F } else { code | 0x80 };
        self.fifo.push_back(byte);
        true
    }

    /// Read 8251A status register: TxRDY (0x01) | TxE (0x04) | RxRDY (0x02 if data ready).
    pub fn read_status(&self) -> u8 {
        let mut s = 0x05u8; // TxRDY | TxE
        if !self.fifo.is_empty() {
            s |= 0x02; // RxRDY
        }
        s
    }

    /// Pop next scan code. Returns `(byte, has_more_in_fifo)`.
    pub fn read_data(&mut self) -> (u8, bool) {
        if let Some(b) = self.fifo.pop_front() {
            self.last_byte = b;
        }
        (self.last_byte, !self.fifo.is_empty())
    }

    pub fn write_cmd(&mut self, _val: u8) {}
    pub fn write_data(&mut self, _val: u8) {}
}
