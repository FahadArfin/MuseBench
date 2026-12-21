//! Compatibility-package CLI for a single privately staged print job.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
fn ordinary_file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let info = fs::symlink_metadata(path).map_err(|_| "input unavailable")?;
    if !info.is_file() || info.file_type().is_symlink() || info.len() > max {
        return Err("input is not bounded ordinary file".into());
    }
    // The file may grow after the metadata check; bound the read itself too.
    let file = File::open(path).map_err(|_| "input read failed")?;
    bounded_read(file, max)
}
fn bounded_read(reader: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    reader.take(max.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| "input read failed")?;
    if data.len() as u64 > max {
        return Err("input is not bounded ordinary file".into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn bounded_read_rejects_growth_past_limit() {
        assert_eq!(bounded_read(&b""[..], 0).unwrap(), b"");
        assert_eq!(bounded_read(&b"abcd"[..], 4).unwrap(), b"abcd");
        assert!(bounded_read(&b"abcde"[..], 4).is_err());
    }
}
pub(crate) fn run(args: &[String]) -> Result<(), String> {
    if args.len() != 2 || args[0] != "--native-work-pdf-helper" {
        return Err("fixed PDF helper arguments required".into());
    }
    let dir = PathBuf::from(&args[1]);
    if !dir.is_absolute() {
        return Err("private PDF directory required".into());
    }
    let meta = fs::symlink_metadata(&dir).map_err(|_| "PDF directory unavailable")?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("PDF directory is not ordinary".into());
    }
    let data = ordinary_file(&dir.join("native-pdf-input.json"), 2 * 1024 * 1024)?;
    let input: crate::work_pdf_render::Input =
        serde_json::from_slice(&data).map_err(|_| "PDF input malformed")?;
    let pdf = crate::work_pdf_render::render(&dir, input)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("native-pdf-output.pdf"))
        .map_err(|_| "PDF output reservation failed")?;
    file.write_all(&pdf)
        .and_then(|_| file.sync_all())
        .map_err(|_| "PDF output write failed".into())
}
