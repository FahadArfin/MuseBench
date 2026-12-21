//! One selected saved Work export over the retained ordinary worker.
#[path = "ordinary_work_export_writers.rs"]
mod native_writers;
use native_writers::{encode_saved_pixels, render_saved_subtitles};
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};

pub struct OfficeExportTicket(Receiver<OfficeExportResult>);
pub enum OfficeExportResult {
    Saved {
        path: String,
        bytes: u64,
        warnings: Vec<String>,
    },
    Failed {
        path: Option<String>,
        unknown: bool,
    },
}
impl OfficeExportTicket {
    pub fn poll(&self) -> Option<OfficeExportResult> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(OfficeExportResult::Failed {
                path: None,
                unknown: true,
            }),
        }
    }
}
impl OrdinaryCodeActor {
    pub fn office_export(
        &self,
        item: String,
        library: musebench_core::protocol::Revision,
        document: u64,
        format: &str,
    ) -> Result<OfficeExportTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&item)
            || document > 9_007_199_254_740_991
            || !matches!(format, "docx" | "pptx" | "png" | "jpeg" | "webp" | "srt" | "vtt")
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::OfficeExport(
                item,
                library,
                document,
                format.into(),
                tx,
            ))
            .map_err(|_| HostError::Rejected)?;
        Ok(OfficeExportTicket(rx))
    }
}
impl Lane {
    fn office_frame(
        &mut self,
        kind: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-office-{}", self.sequence);
        let kind = format!("ordinary-work-export-{kind}");
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":kind,"generation":self.generation,"requestId":id,"params":params}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw.as_object().is_none_or(|o| o.len() != 5)
            || raw["protocol"] != 1
            || raw["kind"] != format!("{kind}-response")
            || raw["generation"] != self.generation
            || raw["requestId"] != id
        {
            return Err(HostError::UnknownOutcome);
        }
        if let Some(error) = raw.get("error") {
            return Err(if error == &json!({"code":"unavailable"}) {
                HostError::Rejected
            } else {
                HostError::UnknownOutcome
            });
        }
        raw.get("result").cloned().ok_or(HostError::UnknownOutcome)
    }
    pub(super) fn office_export(
        &mut self,
        item: String,
        library: musebench_core::protocol::Revision,
        document: u64,
        format: String,
    ) -> OfficeExportResult {
        let (mut output, mut spool, path) = match self.worker.create_work_export_files(&format) {
            Ok(value) => value,
            Err(_) => {
                return OfficeExportResult::Failed {
                    path: None,
                    unknown: true,
                };
            }
        };
        let path = musebench_platform::process::normal_path(&path);
        let mut touched = false;
        let mut transfer: Option<String> = None;
        let mut warnings = Vec::new();
        let result = (|| -> Result<u64, HostError> {
            let deadline = Instant::now() + Duration::from_secs(120);
            let opened=self.office_frame("open",json!({"itemId":item,"libraryRevision":library,"documentRevision":document,"format":format}),deadline)?;
            let subtitles = matches!(format.as_str(), "srt" | "vtt");
            let pixels = matches!(format.as_str(), "png" | "jpeg") && opened["payload"] == "rgba8-zlib-v1";
            let obj = opened
                .as_object()
                .filter(|o| o.len() == if subtitles || pixels { 9 } else { 8 })
                .ok_or(HostError::UnknownOutcome)?;
            let id = obj
                .get("transferId")
                .and_then(Value::as_str)
                .filter(|v| musebench_core::protocol::valid_identifier(v))
                .ok_or(HostError::UnknownOutcome)?
                .to_owned();
            transfer = Some(id.clone());
            let total = obj
                .get("totalBytes")
                .and_then(Value::as_u64)
                .filter(|n| *n > 0 && *n <= 32 * 1024 * 1024)
                .ok_or(HostError::UnknownOutcome)?;
            let digest = obj
                .get("sha256")
                .and_then(Value::as_str)
                .filter(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
                .ok_or(HostError::UnknownOutcome)?
                .to_owned();
            if subtitles && (opened["payload"] != "subtitle-cues-v1"
                || total > 16 * 1024 * 1024 || opened["warnings"].as_array().is_none_or(|v| !v.is_empty()))
                || opened["itemId"] != item
                || opened["libraryRevision"] != json!(library)
                || opened["documentRevision"] != document
                || opened["format"] != format
                || opened["warnings"].as_array().is_none_or(|v| {
                    v.len() > 32
                        || v.iter()
                            .any(|v| v.as_str().is_none_or(|s| s.encode_utf16().count() > 500))
                })
            {
                return Err(HostError::UnknownOutcome);
            }
            warnings = opened["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            let mut offset = 0u64;
            let mut hash = Sha256::new();
            while offset < total {
                let value =
                    self.office_frame("chunk", json!({"transferId":id,"offset":offset}), deadline)?;
                if value.as_object().is_none_or(|o| o.len() != 4)
                    || value["transferId"] != id
                    || value["offset"] != offset
                {
                    return Err(HostError::UnknownOutcome);
                }
                let text = value["data"]
                    .as_str()
                    .filter(|s| s.len() <= 44_000)
                    .ok_or(HostError::UnknownOutcome)?;
                let mut bytes = STANDARD
                    .decode(text)
                    .map_err(|_| HostError::UnknownOutcome)?;
                if bytes.is_empty()
                    || bytes.len() > 32 * 1024
                    || STANDARD.encode(&bytes) != text
                    || offset + bytes.len() as u64 > total
                    || (if offset + bytes.len() as u64 == total {
                        !value["nextOffset"].is_null()
                    } else {
                        value["nextOffset"].as_u64() != Some(offset + bytes.len() as u64)
                    })
                {
                    return Err(HostError::UnknownOutcome);
                }
                hash.update(&bytes);
                spool.write_all(&bytes).map_err(|_| HostError::Rejected)?;
                offset += bytes.len() as u64;
                bytes.fill(0);
            }
            if format!("{:x}", hash.finalize()) != digest {
                return Err(HostError::UnknownOutcome);
            }
            spool
                .flush()
                .and_then(|_| spool.sync_all())
                .and_then(|_| spool.seek(SeekFrom::Start(0)).map(|_| ()))
                .map_err(|_| HostError::Rejected)?;
            let closed = self.office_frame("close", json!({"transferId":id}), deadline)?;
            transfer = None;
            if closed != json!({"released":true,"complete":true}) {
                return Err(HostError::Rejected);
            }
            // Re-read the held spool after source release before touching output.
            let mut verified = Sha256::new();
            let mut verify_buf = [0u8; 32 * 1024];
            let mut read = 0u64;
            let mut valid_header = false;
            let mut png_size = None;
            let mut native_source = Zeroizing::new(Vec::new());
            loop {
                let n = spool
                    .read(&mut verify_buf)
                    .map_err(|_| HostError::UnknownOutcome)?;
                if n == 0 {
                    break;
                }
                if read == 0 {
                    valid_header = if subtitles || pixels || matches!(format.as_str(),"jpeg"|"webp") {true} else if format == "png" { n >= 24 && verify_buf[..8] == [137,80,78,71,13,10,26,10] && verify_buf[12..16] == *b"IHDR" && { let width=u32::from_be_bytes(verify_buf[16..20].try_into().unwrap());let height=u32::from_be_bytes(verify_buf[20..24].try_into().unwrap());if width>0&&height>0&&u64::from(width)*u64::from(height)<=16_000_000 { png_size=Some((width,height));true } else { false } } } else { n >= 4 && verify_buf[..4] == [0x50, 0x4b, 0x03, 0x04] };
                }
                read = read
                    .checked_add(n as u64)
                    .filter(|n| *n <= total)
                    .ok_or(HostError::UnknownOutcome)?;
                if subtitles || pixels { native_source.extend_from_slice(&verify_buf[..n]); }
                verified.update(&verify_buf[..n]);
            }
            verify_buf.fill(0);
            if !valid_header || read != total || format!("{:x}", verified.finalize()) != digest {
                return Err(HostError::UnknownOutcome);
            }
            let rendered = if subtitles {
                let (text, native_warnings) = render_saved_subtitles(&native_source, &format)?;
                warnings = native_warnings;
                Some(text.into_bytes())
            } else if pixels {
                Some(encode_saved_pixels(&native_source, &format)?)
            } else { None };
            drop(native_source);
            let (total, digest) = if let Some(rendered) = rendered {
                let bytes = Zeroizing::new(rendered);
                let output_digest = format!("{:x}", Sha256::digest(&*bytes));
                // Keep the publication path identical across formats. Only the private
                // delete-on-close spool changes from verified source to rendered output.
                spool.rewind()
                    .and_then(|_| spool.write_all(&bytes))
                    .and_then(|_| spool.set_len(bytes.len() as u64))
                    .and_then(|_| spool.sync_all())
                    .map_err(|_| HostError::Rejected)?;
                (bytes.len() as u64, output_digest)
            } else {
                (total, digest)
            };
            if matches!(format.as_str(),"png"|"jpeg"|"webp") {
                png_size=Some(verify_raster_spool(std::io::BufReader::new(&mut spool),&format)?);
            }
            if let Some((width,height))=png_size {warnings.push(format!("Image dimensions: {width} × {height} pixels"));}
            spool.rewind().map_err(|_| HostError::UnknownOutcome)?;
            self.worker
                .verify_work_export_owner()
                .map_err(|_| HostError::UnknownOutcome)?;
            touched = true;
            let mut buffer = [0u8; 32 * 1024];
            let mut remaining = total;
            while remaining > 0 {
                let wanted = (remaining as usize).min(buffer.len());
                let n = spool
                    .read(&mut buffer[..wanted])
                    .map_err(|_| HostError::UnknownOutcome)?;
                if n == 0 {
                    return Err(HostError::UnknownOutcome);
                }
                output
                    .write_all(&buffer[..n])
                    .map_err(|_| HostError::UnknownOutcome)?;
                remaining -= n as u64;
            }
            buffer.fill(0);
            output
                .flush()
                .and_then(|_| output.sync_all())
                .map_err(|_| HostError::UnknownOutcome)?;
            self.worker
                .verify_work_export_owner()
                .map_err(|_| HostError::UnknownOutcome)?;
            // Check the published handle itself, not just the private spool.
            output.rewind().map_err(|_| HostError::UnknownOutcome)?;
            let mut output_hash = Sha256::new();
            let mut output_count = 0u64;
            let mut output_buf = [0u8; 32 * 1024];
            loop {
                let n = output.read(&mut output_buf).map_err(|_| HostError::UnknownOutcome)?;
                if n == 0 { break; }
                output_count = output_count.checked_add(n as u64).filter(|v| *v <= total).ok_or(HostError::UnknownOutcome)?;
                output_hash.update(&output_buf[..n]);
            }
            output_buf.fill(0);
            if output_count != total || format!("{:x}",output_hash.finalize()) != digest { return Err(HostError::UnknownOutcome); }
            self.worker.verify_work_export_owner().map_err(|_| HostError::UnknownOutcome)?;
            Ok(total)
        })();
        if let Some(id) = transfer {
            let _ = self.office_frame("close", json!({"transferId":id}), Instant::now() + TIMEOUT);
        }
        match result {
            Ok(bytes) => OfficeExportResult::Saved {
                path,
                bytes,
                warnings,
            },
            Err(error) => OfficeExportResult::Failed {
                path: Some(path),
                unknown: touched || !matches!(error, HostError::Rejected),
            },
        }
    }
}

// Verify the complete encoded raster, independently of the source's byte hash,
// before any output bytes are published. The existing spool limit is 32 MiB.
fn verify_raster_spool<R: std::io::BufRead + Seek>(mut input: R, format: &str) -> Result<(u32,u32),HostError> {
    let format=match format {"png"=>image::ImageFormat::Png,"jpeg"=>image::ImageFormat::Jpeg,"webp"=>image::ImageFormat::WebP,_=>return Err(HostError::Rejected)};
    input.rewind().map_err(|_|HostError::UnknownOutcome)?;
    let (width,height)=image::ImageReader::with_format(&mut input,format).into_dimensions().map_err(|_|HostError::Rejected)?;
    if width==0 || height==0 || u64::from(width)*u64::from(height)>16_000_000 {return Err(HostError::Rejected);}
    input.rewind().map_err(|_|HostError::UnknownOutcome)?;
    let mut reader=image::ImageReader::with_format(input,format);
    let mut limits=image::Limits::default();limits.max_image_width=Some(width);limits.max_image_height=Some(height);limits.max_alloc=Some(128*1024*1024);reader.limits(limits);
    let decoded=reader.decode().map_err(|_|HostError::Rejected)?;
    if decoded.width()!=width || decoded.height()!=height {return Err(HostError::Rejected);}
    Ok((width,height))
}

#[cfg(test)]
mod raster_export_tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn raster_spools_require_complete_correctly_typed_images() {
        for (name,format) in [("png",image::ImageFormat::Png),("jpeg",image::ImageFormat::Jpeg),("webp",image::ImageFormat::WebP)] {
            let image=image::DynamicImage::ImageRgb8(image::ImageBuffer::from_pixel(3,2,image::Rgb([37,68,204])));
            let mut encoded=Cursor::new(Vec::new());image.write_to(&mut encoded,format).unwrap();
            assert_eq!(verify_raster_spool(Cursor::new(encoded.get_ref()),name).unwrap(),(3,2));
            assert!(verify_raster_spool(Cursor::new(&encoded.get_ref()[..10]),name).is_err());
            assert!(verify_raster_spool(Cursor::new(encoded.get_ref()),if name=="jpeg" {"webp"} else {"jpeg"}).is_err());
        }
    }
}
