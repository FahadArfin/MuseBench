fn image_display_name(name: &str) -> String {
    let mut units = 0;
    name.chars().take_while(|ch| {
        units += ch.len_utf16();
        units <= 160
    }).collect()
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn image_display_name_preserves_utf16_boundaries() {
    let name = format!("{}😀.png", "a".repeat(159));
    assert_eq!(image_display_name(&name), "a".repeat(159));
    let name = format!("{}😀.png", "a".repeat(158));
    assert_eq!(image_display_name(&name), format!("{}😀", "a".repeat(158)));
    assert_eq!(image_display_name("photo.png"), "photo.png");
}

pub(in crate::ordinary_profile) struct SelectedImageBlob {
    metadata: Value,
    reference: ImageRef,
    bytes: Vec<u8>,
}
impl SelectedImageBlob {
    pub(in crate::ordinary_profile) fn open(file: File, name: &str) -> Result<Self> {
        check_regular(&file, file_identity(&file)?)?;
        let mime = match name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("webp") => "image/webp",
            _ => return Err(Unsupported),
        };
        if name.is_empty()
            || name
                .chars()
                .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        {
            return Err(Unsupported);
        }
        // The original image store bounds the persisted display name in UTF-16 units.
        let name = image_display_name(name);
        let bytes = bounded_bytes(&file, 8 * 1024 * 1024)?;
        Self::validated(bytes, &name, mime)
    }

    fn validated(bytes: Vec<u8>, name: &str, mime: &str) -> Result<Self> {
        if crate::image_media::decode_raster(&bytes, mime).is_none() {
            return Err(Unsupported);
        }
        let id = format!("{:x}", Sha256::digest(&bytes));
        let item = json!({"id":id,"mime":mime,"bytes":bytes.len(),"name":name});
        let blob = image_ref(&item)?;
        Ok(Self {
            metadata: item,
            reference: blob,
            bytes,
        })
    }
    pub(in crate::ordinary_profile) fn append(&self, draft: &mut Value) -> Result<()> {
        if draft.get("images").is_none() {
            draft["images"] = json!([]);
        }
        let rows = draft["images"].as_array_mut().ok_or(Unsupported)?;
        if rows.len() >= 4 || rows.iter().any(|i| i["id"] == self.metadata["id"]) {
            return Err(Unsupported);
        }
        rows.push(self.metadata.clone());
        Ok(())
    }
    pub(in crate::ordinary_profile) fn publish(
        &self,
        roots: &OrdinarySourceRoots,
        project: &str,
    ) -> Result<(bool, File)> {
        let dir = image_directory(roots, project)?;
        let created = optional_leaf(&dir.dir.file, &self.reference.leaf, true)?.is_none();
        let published =
            store_blob(&dir.dir.file, &self.reference.leaf, &self.bytes, true)?.ok_or(Stale)?;
        dir.verify(roots)?;
        Ok((created, published))
    }
    pub(in crate::ordinary_profile) fn discard_unreferenced(
        &self,
        db: &Connection,
        roots: &OrdinarySourceRoots,
        project: &str,
    ) -> Result<()> {
        release(
            roots,
            project,
            unreferenced(db, project, std::slice::from_ref(&self.reference))?,
        )
    }
}

#[cfg(test)]
#[test]
fn saved_png_paste_reuses_image_validation_and_attachment_limits() {
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&[1, 2, 3, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    let image = SelectedImageBlob::validated(bytes.clone(), "Pasted screenshot.png", "image/png")
        .unwrap();
    let mut value = json!({"text":"Keep this", "images":[]});
    image.append(&mut value).unwrap();
    assert_eq!(value["text"], "Keep this");
    assert_eq!(value["images"][0]["mime"], "image/png");
    assert!(matches!(image.append(&mut value), Err(Unsupported)));
    assert_eq!(value["images"].as_array().unwrap().len(), 1);
    value["images"] = json!([{"id":"a"},{"id":"b"},{"id":"c"},{"id":"d"}]);
    assert!(matches!(image.append(&mut value), Err(Unsupported)));
    bytes.truncate(12);
    assert!(matches!(SelectedImageBlob::validated(bytes, "Pasted screenshot.png", "image/png"), Err(Unsupported)));
}
