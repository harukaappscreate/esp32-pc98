//! USB 2.0 Full-Speed Composite Device: CDC-ACM Serial + UAC 1.0 Audio IN (`esp32-pc98`).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Runs on the ESP32-S3 native USB-OTG FS peripheral (GPIO20 D+, GPIO19 D-).
//! - Function 1 (Interfaces 0 & 1): CDC-ACM Serial (`esp32-pc98`) for browser
//!   keyboard/gamepad input, framed RLE16 video/audio streaming, and logs.
//! - Function 2 (Interfaces 2 & 3): UAC 1.0 Audio Streaming IN
//!   (`esp32-pc98 Audio`, 32 kHz 16-bit stereo PCM).

use alloc::boxed::Box;
use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use core::future::Future;
use core::pin::{pin, Pin};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use critical_section::Mutex;
use embassy_usb_driver::{Bus as _, Driver as _, EndpointAddress, EndpointError, EndpointType, Event};
use esp_hal::delay::Delay;
use esp_hal::time::{Duration, Instant};
use esp_hal::usb::otg::embassy_usb_device::{Bus, Config, Driver};
use esp_hal::usb::otg::Usb;

pub const SAMPLE_RATE: u32 = 32_000;
const PCM_CAP_FRAMES: usize = 2048; // 64 ms at 32 kHz

const EP_CDC_INT: u8 = 0x81;
const EP_CDC_OUT: u8 = 0x02;
const EP_CDC_IN: u8 = 0x82;
const EP_AUDIO_IN: u8 = 0x83;
const AUDIO_MPS: u16 = 128; // 32 stereo 16-bit frames/ms at 32 kHz

// ---------------------------------------------------------------------------
// Shared flags and rings (Core 0 <-> Core 1)

pub static USB_CDC_ACTIVE: AtomicBool = AtomicBool::new(false);
pub static USB_AUDIO_STREAMING: AtomicBool = AtomicBool::new(false);
pub static USB_BOOTLOADER_REQ: AtomicBool = AtomicBool::new(false);
pub static USB_ISO_PACKETS: AtomicU32 = AtomicU32::new(0);
pub static USB_OUT_PACKETS: AtomicU32 = AtomicU32::new(0);

const CDC_TX_CAP: usize = 4096;
const CDC_RX_CAP: usize = 512;
const STREAM_TX_CAP: usize = 24_576;

struct ByteRing<const N: usize> {
    buf: [u8; N],
    head: usize,
    tail: usize,
    len: usize,
}

impl<const N: usize> ByteRing<N> {
    const fn new() -> Self {
        Self { buf: [0; N], head: 0, tail: 0, len: 0 }
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn free(&self) -> usize {
        N - self.len
    }

    fn push(&mut self, b: u8) {
        if self.len == N {
            self.tail = (self.tail + 1) % N;
            self.len -= 1;
        }
        self.buf[self.head] = b;
        self.head = (self.head + 1) % N;
        self.len += 1;
    }

    fn push_slice(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    fn push_exact(&mut self, bytes: &[u8]) -> bool {
        if self.free() < bytes.len() {
            return false;
        }
        for &b in bytes {
            self.buf[self.head] = b;
            self.head = (self.head + 1) % N;
        }
        self.len += bytes.len();
        true
    }

    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let b = self.buf[self.tail];
        self.tail = (self.tail + 1) % N;
        self.len -= 1;
        Some(b)
    }

    fn pop_slice(&mut self, dst: &mut [u8]) -> usize {
        let n = self.len.min(dst.len());
        for slot in &mut dst[..n] {
            *slot = self.buf[self.tail];
            self.tail = (self.tail + 1) % N;
        }
        self.len -= n;
        n
    }

    fn peek_u16(&self) -> Option<u16> {
        if self.len < 2 {
            return None;
        }
        let lo = self.buf[self.tail];
        let hi = self.buf[(self.tail + 1) % N];
        Some(u16::from_le_bytes([lo, hi]))
    }

    fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.len = 0;
    }
}

static CDC_TX: Mutex<RefCell<ByteRing<CDC_TX_CAP>>> = Mutex::new(RefCell::new(ByteRing::new()));
static CDC_RX: Mutex<RefCell<ByteRing<CDC_RX_CAP>>> = Mutex::new(RefCell::new(ByteRing::new()));
static STREAM_TX: Mutex<RefCell<ByteRing<STREAM_TX_CAP>>> = Mutex::new(RefCell::new(ByteRing::new()));
static CDC_TX_NONEMPTY: AtomicBool = AtomicBool::new(false);
static STREAM_TX_NONEMPTY: AtomicBool = AtomicBool::new(false);

pub fn cdc_write(bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    critical_section::with(|cs| {
        if let Ok(mut tx) = CDC_TX.borrow(cs).try_borrow_mut() {
            tx.push_slice(bytes);
            CDC_TX_NONEMPTY.store(true, Ordering::Release);
        }
    });
}

pub fn cdc_read_byte() -> Option<u8> {
    critical_section::with(|cs| CDC_RX.borrow(cs).try_borrow_mut().ok()?.pop())
}

/// Queue one complete framed chunk (`0x1E...0x1D`) atomically with a 2-byte length prefix.
/// Returns `false` if the ring does not currently have space (never splits a chunk).
pub fn stream_push_chunk(framed: &[u8]) -> bool {
    stream_push_chunk_reserved(framed, 0)
}

/// Queue a live video chunk while preserving `6144` bytes (~40 ms) of headroom for audio chunks.
pub fn stream_push_video_chunk(framed: &[u8]) -> bool {
    stream_push_chunk_reserved(framed, 6144)
}

fn stream_push_chunk_reserved(framed: &[u8], reserve: usize) -> bool {
    if framed.is_empty() || framed.len() > u16::MAX as usize {
        return false;
    }
    let len_bytes = (framed.len() as u16).to_le_bytes();
    critical_section::with(|cs| {
        let mut q = STREAM_TX.borrow(cs).borrow_mut();
        if q.free() < framed.len() + 2 + reserve {
            return false;
        }
        let ok1 = q.push_exact(&len_bytes);
        let ok2 = q.push_exact(framed);
        if ok1 && ok2 {
            STREAM_TX_NONEMPTY.store(true, Ordering::Release);
            true
        } else {
            false
        }
    })
}

pub fn stream_clear() {
    critical_section::with(|cs| {
        STREAM_TX.borrow(cs).borrow_mut().clear();
        STREAM_TX_NONEMPTY.store(false, Ordering::Release);
    });
}

fn cdc_tx_is_empty() -> bool {
    !CDC_TX_NONEMPTY.load(Ordering::Acquire)
}

fn cdc_tx_pop(dst: &mut [u8]) -> usize {
    if !CDC_TX_NONEMPTY.load(Ordering::Acquire) {
        return 0;
    }
    critical_section::with(|cs| {
        CDC_TX
            .borrow(cs)
            .try_borrow_mut()
            .map(|mut tx| {
                let n = tx.pop_slice(dst);
                CDC_TX_NONEMPTY.store(!tx.is_empty(), Ordering::Release);
                n
            })
            .unwrap_or(0)
    })
}

fn cdc_rx_push(bytes: &[u8]) {
    critical_section::with(|cs| {
        if let Ok(mut rx) = CDC_RX.borrow(cs).try_borrow_mut() {
            rx.push_slice(bytes);
        }
    });
}

// ---------------------------------------------------------------------------
// Thread-safe stereo PCM ring (Core 0 pushes, Core 1 pops for UAC 1.0 ISO IN)

struct PcmRingInner {
    buf: [i16; PCM_CAP_FRAMES * 2],
    head: usize,
    tail: usize,
    len_frames: usize,
}

impl PcmRingInner {
    const fn new() -> Self {
        Self {
            buf: [0; PCM_CAP_FRAMES * 2],
            head: 0,
            tail: 0,
            len_frames: 0,
        }
    }

    fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.len_frames = 0;
    }

    fn push_interleaved(&mut self, samples: &[i16]) {
        let frames = samples.len() / 2;
        for i in 0..frames {
            if self.len_frames == PCM_CAP_FRAMES {
                break;
            }
            let idx = self.head * 2;
            self.buf[idx] = samples[i * 2];
            self.buf[idx + 1] = samples[i * 2 + 1];
            self.head = (self.head + 1) % PCM_CAP_FRAMES;
            self.len_frames += 1;
        }
    }

    fn pop_le_bytes(&mut self, frames: usize, dst: &mut [u8]) -> usize {
        let got = self.len_frames.min(frames);
        for i in 0..got {
            let idx = self.tail * 2;
            let l = self.buf[idx].to_le_bytes();
            let r = self.buf[idx + 1].to_le_bytes();
            let o = i * 4;
            dst[o] = l[0];
            dst[o + 1] = l[1];
            dst[o + 2] = r[0];
            dst[o + 3] = r[1];
            self.tail = (self.tail + 1) % PCM_CAP_FRAMES;
        }
        self.len_frames -= got;
        if got < frames {
            dst[got * 4..frames * 4].fill(0);
        }
        got
    }
}

static PCM_RING: Mutex<RefCell<PcmRingInner>> = Mutex::new(RefCell::new(PcmRingInner::new()));

pub fn push_pcm_from_core0(samples: &[i16]) {
    if samples.is_empty() || !USB_AUDIO_STREAMING.load(Ordering::Acquire) {
        return;
    }
    critical_section::with(|cs| {
        PCM_RING.borrow(cs).borrow_mut().push_interleaved(samples);
    });
}

// ---------------------------------------------------------------------------
// ROM download boot (easy re-flashing without holding buttons)

pub fn leave_bus() {
    const OTG_DCTL: *mut u32 = 0x6008_0804 as *mut u32;
    const RTC_CNTL_USB_CONF: *mut u32 = 0x6000_8120 as *mut u32;

    unsafe {
        let dctl = OTG_DCTL.read_volatile();
        OTG_DCTL.write_volatile(dctl | (1 << 1));
    }
    Delay::new().delay_millis(50);

    unsafe {
        let usb_conf = RTC_CNTL_USB_CONF.read_volatile();
        RTC_CNTL_USB_CONF.write_volatile(usb_conf & !((1 << 19) | (1 << 20)));
    }
}

pub fn enter_download_mode() -> ! {
    const RTC_CNTL_OPTION1: *mut u32 = 0x6000_812C as *mut u32;
    leave_bus();
    unsafe {
        let opt1 = RTC_CNTL_OPTION1.read_volatile();
        RTC_CNTL_OPTION1.write_volatile(opt1 | 1);
    }
    esp_hal::system::software_reset()
}

// ---------------------------------------------------------------------------
// USB-OTG endpoint buffer and descriptors

static mut EP_OUT_BUF: [u8; 256] = [0; 256];

pub fn ep_out_buf() -> &'static mut [u8] {
    unsafe { &mut *core::ptr::addr_of_mut!(EP_OUT_BUF) }
}

const DEVICE_DESC: [u8; 18] = [
    18, 0x01, 0x00, 0x02,
    0xEF, 0x02, 0x01, 64,
    0x3A, 0x30, // idVendor 0x303A (Espressif)
    0x02, 0x40, // idProduct 0x4002
    0x00, 0x02, // bcdDevice 2.00
    1, 2, 3, 1,
];

const CONFIG_DESC: [u8; 174] = [
    9, 0x02, 174, 0x00, 4, 1, 0, 0x80, 250,

    // Function 1: CDC-ACM Serial (interfaces 0..2)
    8, 0x0B, 0, 2, 0x02, 0x02, 0x01, 4,
    9, 0x04, 0, 0, 1, 0x02, 0x02, 0x01, 4,
    5, 0x24, 0x00, 0x10, 0x01,
    5, 0x24, 0x01, 0x00, 0x01,
    4, 0x24, 0x02, 0x02,
    5, 0x24, 0x06, 0x00, 0x01,
    7, 0x05, EP_CDC_INT, 0x03, 8, 0, 255,
    9, 0x04, 1, 0, 2, 0x0A, 0x00, 0x00, 0,
    7, 0x05, EP_CDC_OUT, 0x02, 64, 0, 0,
    7, 0x05, EP_CDC_IN, 0x02, 64, 0, 0,

    // Function 2: UAC 1.0 Audio Streaming IN (interfaces 2..4)
    8, 0x0B, 2, 2, 0x01, 0x00, 0x00, 5,
    9, 0x04, 2, 0, 0, 0x01, 0x01, 0x00, 5,
    9, 0x24, 0x01, 0x00, 0x01, 30, 0x00, 1, 3,
    12, 0x24, 0x02, 1, 0x03, 0x06, 0, 2, 0x03, 0x00, 0, 0,
    9, 0x24, 0x03, 2, 0x01, 0x01, 0, 1, 0,
    9, 0x04, 3, 0, 0, 0x01, 0x02, 0x00, 0,
    9, 0x04, 3, 1, 1, 0x01, 0x02, 0x00, 0,
    7, 0x24, 0x01, 2, 1, 0x01, 0x00,
    11, 0x24, 0x02, 0x01, 2, 2, 16, 1, 0x00, 0x7D, 0x00,
    9, 0x05, EP_AUDIO_IN, 0x05, AUDIO_MPS as u8, (AUDIO_MPS >> 8) as u8, 1, 0, 0,
    7, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00,
];

fn encode_string_desc(index: u8, out: &mut [u8; 64]) -> Option<usize> {
    if index == 0 {
        out[..4].copy_from_slice(&[4, 0x03, 0x09, 0x04]);
        return Some(4);
    }
    let s = match index {
        1 => "haruka_apps",
        2 => "esp32-pc98",
        3 => "PC980001",
        4 => "esp32-pc98 Serial",
        5 => "esp32-pc98 Audio",
        _ => return None,
    };
    let len = 2 + s.len() * 2;
    if len > out.len() {
        return None;
    }
    out[0] = len as u8;
    out[1] = 0x03;
    for (i, b) in s.bytes().enumerate() {
        out[2 + i * 2] = b;
        out[3 + i * 2] = 0;
    }
    Some(len)
}

fn noop_raw_waker() -> RawWaker {
    fn clone(_: *const ()) -> RawWaker {
        noop_raw_waker()
    }
    fn noop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    RawWaker::new(core::ptr::null(), &VTABLE)
}

fn noop_waker() -> Waker {
    unsafe { Waker::from_raw(noop_raw_waker()) }
}

struct UsbState {
    configured: u8,
    audio_alt: u8,
    dtr: bool,
    line_coding: [u8; 7],
    last_iso_ok: Instant,
    text_waits: bool,
    text_sent: bool,
}

impl UsbState {
    fn new() -> Self {
        let baud = 115_200u32.to_le_bytes();
        Self {
            configured: 0,
            audio_alt: 0,
            dtr: false,
            line_coding: [baud[0], baud[1], baud[2], baud[3], 0, 0, 8],
            last_iso_ok: Instant::now(),
            text_waits: false,
            text_sent: false,
        }
    }

    fn baud(&self) -> u32 {
        u32::from_le_bytes([
            self.line_coding[0],
            self.line_coding[1],
            self.line_coding[2],
            self.line_coding[3],
        ])
    }
}

async fn send_control_in<C: embassy_usb_driver::ControlPipe>(cp: &mut C, data: &[u8], max_len: usize) {
    let len = data.len().min(max_len);
    if len == 0 {
        cp.accept().await;
        return;
    }
    let mps = cp.max_packet_size().max(8);
    let need_zlp = len < max_len && len % mps == 0;
    let mut offset = 0usize;
    while offset < len {
        let end = (offset + mps).min(len);
        let last = end == len && !need_zlp;
        if cp.data_in(&data[offset..end], offset == 0, last).await.is_err() {
            return;
        }
        offset = end;
    }
    if need_zlp {
        let _ = cp.data_in(&[], false, true).await;
    }
}

async fn recv_control_out<C: embassy_usb_driver::ControlPipe>(cp: &mut C, dst: &mut [u8]) -> Result<usize, EndpointError> {
    if dst.is_empty() {
        return Ok(0);
    }
    let mps = cp.max_packet_size().max(8);
    let mut offset = 0usize;
    while offset < dst.len() {
        let end = (offset + mps).min(dst.len());
        let first = offset == 0;
        let last = end == dst.len();
        let n = cp.data_out(&mut dst[offset..end], first, last).await?;
        offset += n;
        if n < mps {
            break;
        }
    }
    Ok(offset)
}

async fn run_control_pipe<'d, C: embassy_usb_driver::ControlPipe>(
    mut cp: C,
    bus: Rc<RefCell<Bus<'d>>>,
    state: Rc<RefCell<UsbState>>,
) {
    let mut str_buf = [0u8; 64];
    let mut out_buf = [0u8; 16];
    loop {
        let setup = cp.setup().await;
        let bm_req = setup[0];
        let b_req = setup[1];
        let w_val = u16::from_le_bytes([setup[2], setup[3]]);
        let w_idx = u16::from_le_bytes([setup[4], setup[5]]);
        let w_len = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        let req_type = bm_req & 0x60;
        let recipient = bm_req & 0x1F;
        let is_in = (bm_req & 0x80) != 0;

        if req_type == 0x00 {
            match (recipient, is_in, b_req) {
                (0, true, 0x00) | (1, true, 0x00) => send_control_in(&mut cp, &[0, 0], w_len).await,
                (2, true, 0x00) => {
                    let stalled = bus.borrow_mut().endpoint_is_stalled(EndpointAddress::from(w_idx as u8));
                    send_control_in(&mut cp, &[stalled as u8, 0], w_len).await;
                }
                (2, false, 0x01) if w_val == 0 => {
                    let ep = w_idx as u8;
                    if ep != 0 {
                        bus.borrow_mut().endpoint_set_stalled(EndpointAddress::from(ep), false);
                    }
                    cp.accept().await;
                }
                (0, false, 0x01) | (1, false, 0x01) => cp.accept().await,
                (2, false, 0x03) if w_val == 0 => {
                    let ep = w_idx as u8;
                    if ep != 0 {
                        bus.borrow_mut().endpoint_set_stalled(EndpointAddress::from(ep), true);
                    }
                    cp.accept().await;
                }
                (0, false, 0x05) => cp.accept_set_address((w_val & 0x7F) as u8).await,
                (0, true, 0x06) => {
                    let desc_type = (w_val >> 8) as u8;
                    let desc_idx = (w_val & 0xFF) as u8;
                    match desc_type {
                        0x01 => send_control_in(&mut cp, &DEVICE_DESC, w_len).await,
                        0x02 => send_control_in(&mut cp, &CONFIG_DESC, w_len).await,
                        0x03 => {
                            if let Some(n) = encode_string_desc(desc_idx, &mut str_buf) {
                                send_control_in(&mut cp, &str_buf[..n], w_len).await;
                            } else {
                                cp.reject().await;
                            }
                        }
                        _ => cp.reject().await,
                    }
                }
                (0, true, 0x08) => {
                    let cfg = state.borrow().configured;
                    send_control_in(&mut cp, &[cfg], w_len).await;
                }
                (0, false, 0x09) => {
                    let cfg = (w_val & 0xFF) as u8;
                    if cfg <= 1 {
                        let on = cfg == 1;
                        {
                            let mut b = bus.borrow_mut();
                            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_INT), on);
                            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_OUT), on);
                            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_IN), on);
                            b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), false);
                        }
                        {
                            let mut st = state.borrow_mut();
                            st.configured = cfg;
                            st.audio_alt = 0;
                            if !on {
                                st.dtr = false;
                            }
                        }
                        USB_AUDIO_STREAMING.store(false, Ordering::Release);
                        cp.accept().await;
                    } else {
                        cp.reject().await;
                    }
                }
                (1, true, 0x0A) => {
                    let alt = if w_idx == 3 { state.borrow().audio_alt } else { 0 };
                    send_control_in(&mut cp, &[alt], w_len).await;
                }
                (1, false, 0x0B) => {
                    if w_idx == 3 && w_val <= 1 {
                        let alt = w_val as u8;
                        let stream = alt == 1;
                        {
                            let mut st = state.borrow_mut();
                            st.audio_alt = alt;
                            if stream {
                                st.last_iso_ok = Instant::now();
                            }
                        }
                        USB_AUDIO_STREAMING.store(stream, Ordering::Release);
                        bus.borrow_mut().endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), stream);
                        cp.accept().await;
                    } else if w_idx < 3 && w_val == 0 {
                        cp.accept().await;
                    } else {
                        cp.reject().await;
                    }
                }
                _ => cp.reject().await,
            }
        } else if req_type == 0x20 {
            match (recipient, is_in, b_req) {
                (1, false, 0x20) if w_len <= out_buf.len() => {
                    if let Ok(n) = recv_control_out(&mut cp, &mut out_buf[..w_len]).await {
                        if n >= 7 {
                            state.borrow_mut().line_coding.copy_from_slice(&out_buf[..7]);
                        }
                        cp.accept().await;
                    }
                }
                (1, true, 0x21) => {
                    let lc = state.borrow().line_coding;
                    send_control_in(&mut cp, &lc, w_len).await;
                }
                (1, false, 0x22) => {
                    let new_dtr = (w_val & 1) != 0;
                    let trigger_boot = {
                        let mut st = state.borrow_mut();
                        let prev = st.dtr;
                        st.dtr = new_dtr;
                        prev && !new_dtr && st.baud() == 1200
                    };
                    if trigger_boot {
                        USB_BOOTLOADER_REQ.store(true, Ordering::Release);
                    }
                    cp.accept().await;
                }
                (1, false, 0x23) => cp.accept().await,
                (2, true, 0x81) if w_idx == EP_AUDIO_IN as u16 && (w_val >> 8) == 0x01 => {
                    let f = SAMPLE_RATE.to_le_bytes();
                    send_control_in(&mut cp, &f[..3], w_len).await;
                }
                (2, false, 0x01) if w_idx == EP_AUDIO_IN as u16 && (w_val >> 8) == 0x01 && w_len <= 4 => {
                    if recv_control_out(&mut cp, &mut out_buf[..w_len]).await.is_ok() {
                        cp.accept().await;
                    }
                }
                _ => cp.reject().await,
            }
        } else {
            cp.reject().await;
        }
    }
}

/// Fast bulk IN pump for framed video/audio chunks from `STREAM_TX`.
mod bulk {
    use super::{EP_CDC_IN, STREAM_TX, STREAM_TX_NONEMPTY};
    use core::sync::atomic::Ordering;

    const OTG: usize = 0x6008_0000;
    const N: usize = (EP_CDC_IN & 0x0F) as usize;
    const GRSTCTL: usize = OTG + 0x010;
    const GDFIFOCFG: usize = OTG + 0x05C;
    const DIEPTXF1: usize = OTG + 0x104;
    const DIEPCTL: usize = OTG + 0x900 + 0x20 * N;
    const DIEPINT: usize = OTG + 0x908 + 0x20 * N;
    const DIEPTSIZ: usize = OTG + 0x910 + 0x20 * N;
    const DTXFSTS: usize = OTG + 0x918 + 0x20 * N;
    const DOEPCTL: usize = OTG + 0xB00 + 0x20 * N;
    const DOEPTSIZ: usize = OTG + 0xB10 + 0x20 * N;
    const FIFO: usize = OTG + 0x1000 * (N + 1);
    const EPENA: u32 = 1 << 31;
    const EPDIS: u32 = 1 << 30;
    const SNAK: u32 = 1 << 27;
    const CNAK: u32 = 1 << 26;
    const INEPNE: u32 = 1 << 6;
    const EPDISD: u32 = 1 << 1;
    const TXFFLSH: u32 = 1 << 5;
    const NAKSTS: u32 = 1 << 17;
    const USBAEP: u32 = 1 << 15;
    const FIFO_WORDS: u32 = 200;
    const PACKET: usize = 64;
    const ONE_PACKET: u32 = 1 << 19 | PACKET as u32;

    fn get(a: usize) -> u32 {
        unsafe { (a as *const u32).read_volatile() }
    }
    fn set(a: usize, v: u32) {
        unsafe { (a as *mut u32).write_volatile(v) }
    }

    pub fn enlarge_fifo() {
        let own = get(DIEPTXF1 + 4 * (N - 1));
        let next = get(DIEPTXF1 + 4 * N);
        let (start, depth) = (own & 0xFFFF, own >> 16);
        let (next_start, next_depth) = (next & 0xFFFF, next >> 16);
        let limit = match get(GDFIFOCFG) >> 16 {
            0 => FIFO_WORDS,
            info => info.min(FIFO_WORDS),
        };
        if start + depth == next_start && next_start + next_depth < limit {
            let moved = limit - next_depth;
            set(DIEPTXF1 + 4 * N, next_depth << 16 | moved);
            set(DIEPTXF1 + 4 * (N - 1), (moved - start) << 16 | start);
            set(GRSTCTL, 0x10 << 6 | TXFFLSH);
            while get(GRSTCTL) & TXFFLSH != 0 {}
        }
    }

    pub fn out_is_shut() -> bool {
        let ctl = get(DOEPCTL);
        ctl & USBAEP != 0 && (ctl & (EPENA | NAKSTS) != EPENA || get(DOEPTSIZ) & 0x1FFF_FFFF != ONE_PACKET)
    }

    pub fn open_out() {
        esp_hal::xtensa_lx::interrupt::free(|| {
            set(DOEPTSIZ, ONE_PACKET);
            set(DOEPCTL, get(DOEPCTL) | CNAK | EPENA);
        });
    }

    pub fn in_transfer() -> bool {
        get(DIEPCTL) & EPENA != 0
    }

    #[derive(Default)]
    pub struct Sender {
        left: usize,
    }

    impl Sender {
        pub fn reset(&mut self) {
            self.left = 0;
        }

        pub fn busy(&self) -> bool {
            self.left > 0
        }

        pub fn abort(&mut self) {
            let wait = |a: usize, bit: u32| (0..10_000).any(|_| get(a) & bit != 0);
            set(DIEPCTL, get(DIEPCTL) | SNAK);
            wait(DIEPINT, INEPNE);
            if get(DIEPCTL) & EPENA != 0 {
                set(DIEPCTL, get(DIEPCTL) | SNAK | EPDIS);
                wait(DIEPINT, EPDISD);
                set(DIEPINT, EPDISD);
            }
            set(GRSTCTL, (N as u32) << 6 | TXFFLSH);
            (0..10_000).any(|_| get(GRSTCTL) & TXFFLSH == 0);
            self.left = 0;
        }

        pub fn pump(&mut self) -> usize {
            if self.left == 0 {
                if in_transfer() || !STREAM_TX_NONEMPTY.load(Ordering::Acquire) {
                    return 0;
                }
                let len = critical_section::with(|cs| {
                    let mut q = STREAM_TX.borrow(cs).borrow_mut();
                    let Some(n) = q.peek_u16() else {
                        STREAM_TX_NONEMPTY.store(false, Ordering::Release);
                        return 0;
                    };
                    let mut hdr = [0u8; 2];
                    let _ = q.pop_slice(&mut hdr);
                    n as usize
                });
                if len == 0 {
                    return 0;
                }
                set(DIEPTSIZ, (len.div_ceil(PACKET) as u32) << 19 | len as u32);
                set(DIEPCTL, get(DIEPCTL) | CNAK | EPENA);
                self.left = len;
            }
            let mut sent = 0;
            let mut room = (get(DTXFSTS) & 0xFFFF) as usize;
            while self.left > 0 {
                let n = self.left.min(PACKET);
                let words = n.div_ceil(4);
                if words > room {
                    break;
                }
                let mut packet = [0u32; PACKET / 4];
                let bytes = unsafe { core::slice::from_raw_parts_mut(packet.as_mut_ptr() as *mut u8, n) };
                critical_section::with(|cs| {
                    let mut q = STREAM_TX.borrow(cs).borrow_mut();
                    let _ = q.pop_slice(bytes);
                    STREAM_TX_NONEMPTY.store(!q.is_empty(), Ordering::Release);
                });
                esp_hal::xtensa_lx::interrupt::free(|| packet[..words].iter().for_each(|&w| set(FIFO, w)));
                room -= words;
                self.left -= n;
                sent += n;
            }
            sent
        }
    }
}

/// Clear `EOPF` before the embassy-usb-synopsys-otg interrupt handler sees it.
mod guard {
    use core::sync::atomic::{AtomicUsize, Ordering};
    use esp_hal::interrupt::{bind_handler, Priority};
    use esp_hal::peripherals::Interrupt;

    const GINTSTS: *mut u32 = 0x6008_0014 as *mut u32;
    const EOPF: u32 = 1 << 15;
    static DRIVER: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" {
        static __INTERRUPTS: [usize; 1];
    }

    #[esp_hal::handler(priority = Priority::max())]
    fn usb_interrupt() {
        unsafe { GINTSTS.write_volatile(EOPF) };
        let driver = DRIVER.load(Ordering::Relaxed);
        if driver != 0 {
            unsafe { core::mem::transmute::<usize, extern "C" fn()>(driver)() }
        }
    }

    pub fn install() {
        let entry = unsafe { (&raw const __INTERRUPTS as *const usize).add(Interrupt::USB as usize) };
        DRIVER.store(unsafe { entry.read_volatile() }, Ordering::Relaxed);
        bind_handler(Interrupt::USB, usb_interrupt);
    }
}

async fn run_cdc_out<E: embassy_usb_driver::EndpointOut>(mut ep: E) {
    let mut buf = [0u8; 64];
    loop {
        ep.wait_enabled().await;
        while let Ok(n) = ep.read(&mut buf).await {
            USB_OUT_PACKETS.fetch_add(1, Ordering::Relaxed);
            if n > 0 {
                cdc_rx_push(&buf[..n]);
            }
        }
    }
}

async fn run_cdc_in<E: embassy_usb_driver::EndpointIn>(mut ep: E, state: Rc<RefCell<UsbState>>) {
    let mut buf = [0u8; 64];
    loop {
        ep.wait_enabled().await;
        loop {
            let ready = {
                let st = state.borrow();
                st.configured != 0 && st.dtr
            };
            if !ready {
                core::future::poll_fn(|_| {
                    let st = state.borrow();
                    if st.configured != 0 && st.dtr { Poll::Ready(()) } else { Poll::Pending }
                })
                .await;
            }
            let n = cdc_tx_pop(&mut buf);
            if n == 0 {
                core::future::poll_fn(|_| {
                    let st = state.borrow();
                    if st.configured == 0 || !st.dtr || !cdc_tx_is_empty() {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
                continue;
            }
            state.borrow_mut().text_waits = true;
            let sent = ep.write(&buf[..n]).await;
            {
                let mut st = state.borrow_mut();
                (st.text_waits, st.text_sent) = (false, true);
            }
            if sent.is_err() {
                break;
            }
            if n == 64 && cdc_tx_is_empty() && ep.write(&[]).await.is_err() {
                break;
            }
        }
    }
}

async fn run_audio_iso_in<E: embassy_usb_driver::EndpointIn>(
    mut ep: E,
    state: Rc<RefCell<UsbState>>,
) {
    let mut pkt = [0u8; AUDIO_MPS as usize];
    loop {
        ep.wait_enabled().await;
        while USB_AUDIO_STREAMING.load(Ordering::Acquire) {
            critical_section::with(|cs| {
                let _ = PCM_RING.borrow(cs).borrow_mut().pop_le_bytes(32, &mut pkt);
            });
            match ep.write(&pkt[..128]).await {
                Ok(()) => {
                    USB_ISO_PACKETS.fetch_add(1, Ordering::Relaxed);
                    state.borrow_mut().last_iso_ok = Instant::now();
                }
                Err(EndpointError::Disabled) => break,
                Err(_) => break,
            }
        }
    }
}

pub struct UsbComposite {
    bus: Rc<RefCell<Bus<'static>>>,
    state: Rc<RefCell<UsbState>>,
    ctrl_fut: Pin<Box<dyn Future<Output = ()>>>,
    cdc_out_fut: Pin<Box<dyn Future<Output = ()>>>,
    cdc_in_fut: Pin<Box<dyn Future<Output = ()>>>,
    iso_in_fut: Pin<Box<dyn Future<Output = ()>>>,
    _ep_cdc_int_keep: Cell<u8>,
    bulk: bulk::Sender,
    text_turn: bool,
    progress: Instant,
    out_shut: Option<Instant>,
    guarded: bool,
}

impl UsbComposite {
    pub fn new(usb: Usb<'static>) -> Self {
        let mut drv = Driver::new(usb, ep_out_buf(), Config::default());
        let _ep_cdc_int = drv
            .alloc_endpoint_in(EndpointType::Interrupt, Some(EndpointAddress::from(EP_CDC_INT)), 8, 255)
            .expect("alloc EP1 IN");
        let ep_cdc_out = drv
            .alloc_endpoint_out(EndpointType::Bulk, Some(EndpointAddress::from(EP_CDC_OUT)), 64, 0)
            .expect("alloc EP2 OUT");
        let ep_cdc_in = drv
            .alloc_endpoint_in(EndpointType::Bulk, Some(EndpointAddress::from(EP_CDC_IN)), 64, 0)
            .expect("alloc EP2 IN");
        let ep_audio_in = drv
            .alloc_endpoint_in(EndpointType::Isochronous, Some(EndpointAddress::from(EP_AUDIO_IN)), AUDIO_MPS, 1)
            .expect("alloc EP3 ISO IN");

        let (bus, cp) = drv.start(64);
        let bus = Rc::new(RefCell::new(bus));
        let state = Rc::new(RefCell::new(UsbState::new()));

        Self {
            bus: bus.clone(),
            state: state.clone(),
            ctrl_fut: Box::pin(run_control_pipe(cp, bus, state.clone())),
            cdc_out_fut: Box::pin(run_cdc_out(ep_cdc_out)),
            cdc_in_fut: Box::pin(run_cdc_in(ep_cdc_in, state.clone())),
            iso_in_fut: Box::pin(run_audio_iso_in(ep_audio_in, state)),
            _ep_cdc_int_keep: Cell::new(0),
            bulk: bulk::Sender::default(),
            text_turn: false,
            progress: Instant::now(),
            out_shut: None,
            guarded: false,
        }
    }

    pub fn port_open(&self) -> bool {
        let st = self.state.borrow();
        st.configured != 0 && st.dtr
    }

    pub fn pump_stream(&mut self) {
        if !self.port_open() {
            return;
        }
        let text = self.text_turn && (self.state.borrow().text_waits || !cdc_tx_is_empty());
        let n = if text && !self.bulk.busy() { 0 } else { self.bulk.pump() };
        self.text_turn |= n > 0;
        if n > 0 || !(self.bulk.busy() || bulk::in_transfer()) {
            self.progress = Instant::now();
        } else if self.progress.elapsed() > Duration::from_millis(1500) {
            self.bulk.abort();
            stream_clear();
        }
    }

    fn watch_out(&mut self) {
        if !bulk::out_is_shut() {
            self.out_shut = None;
        } else if self.out_shut.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(20) {
            self.out_shut = None;
            bulk::open_out();
        }
    }

    pub fn poll(&mut self) {
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);

        let ev = {
            let mut b = self.bus.borrow_mut();
            let mut f = pin!(b.poll());
            match f.as_mut().poll(&mut cx) {
                Poll::Ready(e) => Some(e),
                Poll::Pending => None,
            }
        };
        if !self.guarded {
            self.guarded = true;
            guard::install();
        }
        if let Some(Event::Reset) = ev {
            {
                let mut st = self.state.borrow_mut();
                st.configured = 0;
                st.audio_alt = 0;
                st.dtr = false;
            }
            USB_AUDIO_STREAMING.store(false, Ordering::Release);
            self.bulk.reset();
            stream_clear();
            bulk::enlarge_fifo();
            let mut b = self.bus.borrow_mut();
            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_INT), false);
            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_OUT), false);
            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_IN), false);
            b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), false);
            critical_section::with(|cs| {
                PCM_RING.borrow(cs).borrow_mut().clear();
            });
        }

        let _ = self.ctrl_fut.as_mut().poll(&mut cx);
        let _ = self.cdc_out_fut.as_mut().poll(&mut cx);
        self.watch_out();
        self.pump_stream();
        if !self.bulk.busy() && !bulk::in_transfer() {
            let _ = self.cdc_in_fut.as_mut().poll(&mut cx);
            if core::mem::take(&mut self.state.borrow_mut().text_sent) {
                self.text_turn = false;
            }
        }
        let _ = self.iso_in_fut.as_mut().poll(&mut cx);

        if USB_AUDIO_STREAMING.load(Ordering::Acquire) {
            if self.state.borrow().last_iso_ok.elapsed() > Duration::from_millis(20) {
                let mut b = self.bus.borrow_mut();
                b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), false);
                b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), true);
                self.state.borrow_mut().last_iso_ok = Instant::now();
            }
        }
    }
}
