//! ILI9341 (320x240, SPI2 @ 40 MHz) GDMA driver for PC-9800 output.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Wiring (same as `esp32-x68k`):
//! SCK=GPIO41, MOSI=GPIO42, DC=GPIO2, RESET=GPIO1, CS=GPIO3, LED=3V3.

use esp_hal::dma::DmaTxBuf;
use esp_hal::gpio::Output;
use esp_hal::spi::master::{SpiDma, SpiDmaTransfer};
use esp_hal::time::{Duration, Instant};
use esp_hal::Blocking;
use pc98_core::render::{HALF_H, HALF_W};

pub const W: usize = 320;
pub const H: usize = 240;
pub const BAND: usize = 2;
pub const BAND_BYTES: usize = W * 2 * BAND;

/// Dark-blue RGB565 bar color for top/bottom 20 px margins around 320x200.
const BAR_COLOR: u16 = 0x000A;

pub struct Lcd<'d> {
    spi: Option<SpiDma<'d, Blocking>>,
    dc: Output<'d>,
    rst: Output<'d>,
    tx_a: Option<DmaTxBuf>,
    tx_b: Option<DmaTxBuf>,
    /// The band on its way to the panel while `stream_line` fills the next one.
    sending: Option<SpiDmaTransfer<'d, Blocking, DmaTxBuf>>,
    lines: usize,
}

impl<'d> Lcd<'d> {
    pub fn new(
        spi: SpiDma<'d, Blocking>,
        dc: Output<'d>,
        rst: Output<'d>,
        tx_a: DmaTxBuf,
        tx_b: DmaTxBuf,
    ) -> Self {
        Self {
            spi: Some(spi),
            dc,
            rst,
            tx_a: Some(tx_a),
            tx_b: Some(tx_b),
            sending: None,
            lines: 0,
        }
    }

    fn cmd(&mut self, c: u8, data: &[u8]) {
        let spi = self.spi.as_mut().unwrap();
        self.dc.set_low();
        let _ = spi.write(&[c]);
        if !data.is_empty() {
            self.dc.set_high();
            let _ = spi.write(data);
        }
    }

    fn pause(ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {}
    }

    pub fn init(&mut self) {
        self.rst.set_high();
        Self::pause(5);
        self.rst.set_low();
        Self::pause(20);
        self.rst.set_high();
        Self::pause(150);
        self.cmd(0x01, &[]);
        Self::pause(150);
        self.cmd(0xCB, &[0x39, 0x2C, 0x00, 0x34, 0x02]);
        self.cmd(0xCF, &[0x00, 0xC1, 0x30]);
        self.cmd(0xE8, &[0x85, 0x00, 0x78]);
        self.cmd(0xEA, &[0x00, 0x00]);
        self.cmd(0xED, &[0x64, 0x03, 0x12, 0x81]);
        self.cmd(0xF7, &[0x20]);
        self.cmd(0xC0, &[0x23]);
        self.cmd(0xC1, &[0x10]);
        self.cmd(0xC5, &[0x3E, 0x28]);
        self.cmd(0xC7, &[0x86]);
        self.cmd(0x36, &[0x20 | 0x08]); // Landscape MV | BGR
        self.cmd(0x3A, &[0x55]);        // RGB565
        self.cmd(0xB1, &[0x00, 0x1F]);
        self.cmd(0xB6, &[0x08, 0x82, 0x27]);
        self.cmd(0x11, &[]);
        Self::pause(120);
        self.cmd(0x29, &[]);
        Self::pause(20);
    }

    fn window(&mut self, x0: u16, y0: u16, x1: u16, y1: u16) {
        self.cmd(0x2A, &[(x0 >> 8) as u8, x0 as u8, (x1 >> 8) as u8, x1 as u8]);
        self.cmd(0x2B, &[(y0 >> 8) as u8, y0 as u8, (y1 >> 8) as u8, y1 as u8]);
    }

    pub fn fill_screen(&mut self, rgb565: u16) {
        self.rect(0, 0, W, H, rgb565);
    }

    pub fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, rgb565: u16) {
        if w == 0 || h == 0 || x >= W || y >= H {
            return;
        }
        let x1 = (x + w - 1).min(W - 1);
        let y1 = (y + h - 1).min(H - 1);
        let total_px = (x1 - x + 1) * (y1 - y + 1);
        self.window(x as u16, y as u16, x1 as u16, y1 as u16);
        self.cmd(0x2C, &[]);
        self.dc.set_high();

        let spi = self.spi.as_mut().unwrap();
        let b = rgb565.to_be_bytes();
        let mut line = [0u8; 64];
        for i in 0..32 {
            line[i * 2] = b[0];
            line[i * 2 + 1] = b[1];
        }
        let mut left = total_px;
        while left > 0 {
            let chunk = left.min(32);
            let _ = spi.write(&line[..chunk * 2]);
            left -= chunk;
        }
    }

    /// Stream a pre-rendered `320x200` RGB565 frame centered on the 320x240 panel.
    pub fn draw_rgb565_frame(&mut self, frame: &[u16; (HALF_W * HALF_H) as usize], mut poll: impl FnMut()) {
        self.window(0, 0, (W - 1) as u16, (H - 1) as u16);
        self.cmd(0x2C, &[]);
        self.dc.set_high();

        let spi = self.spi.take().unwrap();
        let mut cur_buf = self.tx_a.take().unwrap();
        let mut alt_buf = self.tx_b.take().unwrap();

        let fill_band = |band: usize, dst: &mut [u8]| {
            for dy in 0..BAND {
                let y = band * BAND + dy;
                let dst_row = &mut dst[dy * W * 2..(dy + 1) * W * 2];
                if y < 20 || y >= 20 + HALF_H as usize {
                    let b = BAR_COLOR.to_be_bytes();
                    for x in 0..W {
                        dst_row[x * 2] = b[0];
                        dst_row[x * 2 + 1] = b[1];
                    }
                } else {
                    let src_row = &frame[(y - 20) * W..(y - 20 + 1) * W];
                    for x in 0..W {
                        let b = src_row[x].to_be_bytes();
                        dst_row[x * 2] = b[0];
                        dst_row[x * 2 + 1] = b[1];
                    }
                }
            }
        };

        cur_buf.set_length(BAND_BYTES);
        fill_band(0, &mut cur_buf.as_mut_slice()[..BAND_BYTES]);
        let mut xfer = match spi.write_buffer(BAND_BYTES, cur_buf) {
            Ok(x) => x,
            Err(_) => panic!("SPI DMA start failed"),
        };

        for band in 1..(H / BAND) {
            alt_buf.set_length(BAND_BYTES);
            fill_band(band, &mut alt_buf.as_mut_slice()[..BAND_BYTES]);
            let (spi_back, done_buf) = xfer.wait();
            poll();
            xfer = match spi_back.write_buffer(BAND_BYTES, alt_buf) {
                Ok(x) => x,
                Err(_) => panic!("SPI DMA chain failed"),
            };
            alt_buf = done_buf;
        }

        let (spi_back, done_buf) = xfer.wait();
        self.spi = Some(spi_back);
        self.tx_a = Some(done_buf);
        self.tx_b = Some(alt_buf);
    }

    /// Begin a 320x200 picture that comes line by line. The bars above and below stay as they are.
    pub fn stream_begin(&mut self) {
        self.window(0, 20, (W - 1) as u16, (19 + HALF_H) as u16);
        self.cmd(0x2C, &[]);
        self.dc.set_high();
        self.lines = 0;
    }

    /// Fill the next line: two dots a word, each big-endian RGB565. Waits only if the panel is
    /// behind by two lines.
    #[inline(always)]
    pub fn stream_line(&mut self, fill: impl FnOnce(&mut [u32])) {
        let half = (self.lines % BAND) * W * 2;
        let buf = self.tx_a.as_mut().unwrap();
        // SAFETY: any bit pattern is a valid `u32`; the DMA buffers are word-aligned (checked below).
        let (head, words, _) = unsafe { buf.as_mut_slice()[half..half + W * 2].align_to_mut::<u32>() };
        assert!(head.is_empty());
        fill(words);
        self.lines += 1;
        if self.lines % BAND == 0 {
            self.stream_band();
        }
    }

    fn stream_band(&mut self) {
        if let Some(xfer) = self.sending.take() {
            let (spi, done) = xfer.wait();
            self.spi = Some(spi);
            self.tx_b = Some(done);
        }
        let mut full = self.tx_a.take().unwrap();
        self.tx_a = self.tx_b.take();
        full.set_length(BAND_BYTES);
        match self.spi.take().unwrap().write_buffer(BAND_BYTES, full) {
            Ok(xfer) => self.sending = Some(xfer),
            Err(_) => panic!("SPI DMA start failed"),
        }
    }

    /// Wait for the last band. Also ends a picture that was given up halfway.
    pub fn stream_end(&mut self) {
        if let Some(xfer) = self.sending.take() {
            let (spi, done) = xfer.wait();
            self.spi = Some(spi);
            self.tx_b = Some(done);
        }
    }
}
