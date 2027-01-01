//! `encode_rle8_row` must keep the exact byte stream the browser page was written against.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use pc98_core::wire::{decode_rle8, encode_rle8_row};

/// The original pixel-at-a-time encoder.
fn reference(pixels: &[u8]) -> Vec<u8> {
    let (n, mut i, mut out) = (pixels.len(), 0, Vec::new());
    while i < n {
        let p = pixels[i];
        let mut run = 1usize;
        while i + run < n && pixels[i + run] == p && run < 129 {
            run += 1;
        }
        if run >= 2 {
            out.extend([(128 + run - 2) as u8, p]);
            i += run;
            continue;
        }
        let lit_start = i;
        i += 1;
        while i < n && (i - lit_start) < 128 {
            if i + 1 < n && pixels[i] == pixels[i + 1] {
                break;
            }
            i += 1;
        }
        out.push((i - lit_start - 1) as u8);
        out.extend_from_slice(&pixels[lit_start..i]);
    }
    out
}

#[test]
fn rle8_stream_is_unchanged() {
    let mut x = 0x1234_5678u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    for case in 0..20_000u32 {
        let len = (next() % 700) as usize;
        let colors = [1, 2, 3, 8, 256][(next() % 5) as usize];
        let stretch = 1 + next() % [1, 4, 300][(next() % 3) as usize];
        let mut row = Vec::new();
        while row.len() < len {
            let c = (next() % colors) as u8;
            for _ in 0..1 + next() % stretch {
                row.push(c);
            }
        }
        row.truncate(len);
        let mut got = Vec::new();
        encode_rle8_row(&row, &mut got);
        assert_eq!(got, reference(&row), "case {case} len {len}");
        let mut back = vec![0u8; len];
        assert_eq!(decode_rle8(&got, &mut back), Some(len));
        assert_eq!(back, row);
    }
}
