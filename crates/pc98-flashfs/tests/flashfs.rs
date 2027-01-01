//! Integration tests for `pc98-flashfs` against `tools/make_flashfs.py`.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use std::path::PathBuf;
use std::process::Command;

use pc98_flashfs::{File, Storage, Volume};

struct MemStorage(Vec<u8>);

impl Storage for MemStorage {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        let start = offset as usize;
        let end = start.saturating_add(buf.len());
        if end > self.0.len() {
            return false;
        }
        buf.copy_from_slice(&self.0[start..end]);
        true
    }
}

#[test]
fn test_mount_list_find_and_read_from_make_flashfs() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let script = repo_root.join("tools").join("make_flashfs.py");

    let tmp_dir = std::env::temp_dir().join(format!("pc98_flashfs_test_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let file_a = tmp_dir.join("DEEPER98.IMG");
    let file_b = tmp_dir.join("FD98.HDM");
    let out_img = tmp_dir.join("pc98_test.img");

    // Multi-cluster payloads (cluster = 2048 B) with deterministic patterns.
    let data_a: Vec<u8> = (0..13_579u32).map(|i| ((i.wrapping_mul(37) ^ 0x5A) & 0xFF) as u8).collect();
    let data_b: Vec<u8> = (0..4_100u32).map(|i| ((i.wrapping_mul(13) + 7) & 0xFF) as u8).collect();
    std::fs::write(&file_a, &data_a).unwrap();
    std::fs::write(&file_b, &data_b).unwrap();

    let status = Command::new("python3")
        .arg(&script)
        .arg("-o")
        .arg(&out_img)
        .arg(&file_a)
        .arg(&file_b)
        .status()
        .expect("run tools/make_flashfs.py");
    assert!(status.success(), "make_flashfs.py must succeed");

    let img_bytes = std::fs::read(&out_img).unwrap();
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let mut storage = MemStorage(img_bytes);
    let vol = Volume::mount(&mut storage).expect("mount FAT16 volume");
    let entries = vol.list(&mut storage).expect("list root directory");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "DEEPER98.IMG");
    assert_eq!(entries[0].size as usize, data_a.len());
    assert_eq!(entries[1].name, "FD98.HDM");
    assert_eq!(entries[1].size as usize, data_b.len());

    // Case-insensitive lookup + full read + random cross-cluster offset read.
    let found = vol.find(&mut storage, "deeper98.img").unwrap().expect("find DEEPER98.IMG");
    let f = File::open(&vol, &mut storage, &found).expect("open file");
    assert_eq!(f.extents.len(), 1, "contiguous file should coalesce to 1 extent");
    let full = f.read_all(&mut storage).expect("read_all");
    assert_eq!(full, data_a);

    let mut slice = vec![0u8; 3000];
    assert!(f.read_at(&mut storage, 2000, &mut slice));
    assert_eq!(&slice[..], &data_a[2000..5000]);
    assert!(!f.read_at(&mut storage, data_a.len() as u32 - 10, &mut slice));
}
