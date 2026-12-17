// Copyright (c) 2023-present, Raphael Amorim.
//
// This source code is licensed under the MIT license found in the
// LICENSE file in the root directory of this source tree.

//! Whole-window PNG snapshot (`Screenshot` action).
//!
//! Capture happens in sugarloaf's CPU renderer, which copies the
//! finished framebuffer before present (see
//! `Sugarloaf::request_snapshot` / `take_snapshot`). This module
//! only turns those pixels into a PNG file under `~/Pictures`.
//! GPU backends never produce a snapshot in v1; the caller logs
//! "snapshot needs CPU renderer" instead.

use rio_backend::sugarloaf::WindowSnapshot;
use std::io::Write;
use std::path::PathBuf;

/// Convert packed `0x00RRGGBB` pixels to packed RGB bytes.
/// The top byte is ignored: the CPU buffer is opaque-packed on
/// Linux, so there is no meaningful alpha to preserve.
fn pixels_to_rgb(pixels: &[u32]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for &px in pixels {
        rgb.push((px >> 16) as u8);
        rgb.push((px >> 8) as u8);
        rgb.push(px as u8);
    }
    rgb
}

/// Encode a snapshot as PNG bytes.
fn encode_png(snapshot: &WindowSnapshot) -> Result<Vec<u8>, String> {
    let expected = (snapshot.width as usize) * (snapshot.height as usize);
    if snapshot.width == 0 || snapshot.height == 0 || snapshot.pixels.len() != expected {
        return Err(format!(
            "snapshot has {} pixels for {}x{} window",
            snapshot.pixels.len(),
            snapshot.width,
            snapshot.height
        ));
    }
    let rgb = pixels_to_rgb(&snapshot.pixels);
    let image = image_rs::ImageBuffer::<image_rs::Rgb<u8>, _>::from_raw(
        snapshot.width,
        snapshot.height,
        rgb,
    )
    .ok_or_else(|| "snapshot buffer does not match dimensions".to_string())?;
    let mut png = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut png),
            image_rs::ImageFormat::Png,
        )
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(png)
}

/// `YYYYMMDD-HHMMSS` for a unix timestamp shifted by `offset_secs`
/// (0 = UTC). Pure civil-from-days conversion (Howard Hinnant's
/// algorithm), so no date/time dependency is needed.
fn timestamp_string(epoch_secs: i64, offset_secs: i64) -> String {
    let secs = epoch_secs + offset_secs;
    let days = secs.div_euclid(86_400);
    let day_secs = secs.rem_euclid(86_400);
    let (hour, minute, second) = (day_secs / 3600, (day_secs % 3600) / 60, day_secs % 60);

    // Civil from days since 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

/// Local-time `YYYYMMDD-HHMMSS` for now. Unix uses `localtime_r`;
/// other platforms fall back to UTC for the filename only.
fn now_timestamp_string() -> String {
    let epoch_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    #[cfg(unix)]
    {
        // SAFETY: `localtime_r` writes into the caller-provided
        // `tm`; both pointers are valid for the call.
        unsafe {
            let time = epoch_secs as libc::time_t;
            let mut tm: libc::tm = std::mem::zeroed();
            if !libc::localtime_r(&time, &mut tm).is_null() {
                return format!(
                    "{:04}{:02}{:02}-{:02}{:02}{:02}",
                    tm.tm_year + 1900,
                    tm.tm_mon + 1,
                    tm.tm_mday,
                    tm.tm_hour,
                    tm.tm_min,
                    tm.tm_sec
                );
            }
        }
    }

    timestamp_string(epoch_secs, 0)
}

/// Save a snapshot as `~/Pictures/rio-YYYYMMDD-HHMMSS.png`,
/// creating `~/Pictures` if needed. Never overwrites: on a name
/// collision a `-1`, `-2`, … suffix is added (`create_new`, so
/// the check and the creation are one step).
pub fn save_snapshot(snapshot: &WindowSnapshot) -> Result<PathBuf, String> {
    let png = encode_png(snapshot)?;
    let home = dirs::home_dir().ok_or_else(|| "no home directory".to_string())?;
    let dir = home.join("Pictures");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;

    let stem = format!("rio-{}", now_timestamp_string());
    write_png_never_overwrite(&dir, &stem, &png)
}

/// Write `png` to `<dir>/<stem>.png`, adding a `-1`, `-2`, …
/// suffix instead of overwriting an existing file.
fn write_png_never_overwrite(
    dir: &std::path::Path,
    stem: &str,
    png: &[u8],
) -> Result<PathBuf, String> {
    for suffix in 0.. {
        let name = if suffix == 0 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{suffix}.png")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(png)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!("cannot create {}: {e}", path.display()));
            }
        }
    }
    unreachable!("suffix loop only exits via return")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(width: u32, height: u32, pixels: Vec<u32>) -> WindowSnapshot {
        WindowSnapshot {
            width,
            height,
            pixels,
        }
    }

    #[test]
    fn pixels_convert_to_rgb_ignoring_top_byte() {
        // 0x00RRGGBB, plus a pixel with junk in the top byte.
        let rgb = pixels_to_rgb(&[0x0012_3456, 0xffab_cdef, 0x0000_0000]);
        assert_eq!(rgb, vec![0x12, 0x34, 0x56, 0xab, 0xcd, 0xef, 0, 0, 0]);
    }

    #[test]
    fn png_encode_produces_valid_png_with_dimensions() {
        let snap = snapshot(
            2,
            2,
            vec![0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0x0012_3456],
        );
        let png = encode_png(&snap).expect("encode");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");

        let decoded = image_rs::load_from_memory(&png).expect("decode");
        assert_eq!(decoded.width(), 2);
        assert_eq!(decoded.height(), 2);
        let rgb = decoded.to_rgb8();
        assert_eq!(rgb.get_pixel(0, 0).0, [255, 0, 0]);
        assert_eq!(rgb.get_pixel(1, 0).0, [0, 255, 0]);
        assert_eq!(rgb.get_pixel(0, 1).0, [0, 0, 255]);
        assert_eq!(rgb.get_pixel(1, 1).0, [0x12, 0x34, 0x56]);
    }

    #[test]
    fn png_encode_rejects_mismatched_pixels() {
        assert!(encode_png(&snapshot(2, 2, vec![0; 3])).is_err());
        assert!(encode_png(&snapshot(0, 2, vec![])).is_err());
    }

    #[test]
    fn save_never_overwrites_existing_file() {
        let dir = std::env::temp_dir()
            .join(format!("rio-snapshot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let first =
            write_png_never_overwrite(&dir, "rio-test", b"one").expect("first write");
        let second =
            write_png_never_overwrite(&dir, "rio-test", b"two").expect("second write");
        let third =
            write_png_never_overwrite(&dir, "rio-test", b"three").expect("third write");

        assert_eq!(first.file_name().unwrap(), "rio-test.png");
        assert_eq!(second.file_name().unwrap(), "rio-test-1.png");
        assert_eq!(third.file_name().unwrap(), "rio-test-2.png");
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamp_formats_known_epochs() {
        assert_eq!(timestamp_string(0, 0), "19700101-000000");
        // 2026-12-17 12:14:36 UTC.
        assert_eq!(timestamp_string(1_797_509_676, 0), "20261217-121436");
        // Same instant at UTC+8.
        assert_eq!(timestamp_string(1_797_509_676, 8 * 3600), "20261217-201436");
        // Leap day: 2024-02-29 23:59:59 UTC.
        assert_eq!(timestamp_string(1_709_251_199, 0), "20240229-235959");
    }
}
