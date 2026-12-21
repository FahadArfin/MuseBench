//! Resolve only raster references on the requested saved paper page.
use super::*;
use musebench_core::work::blocks::pagination::paginate;

const PAGE_ASSETS: usize = 8;
const PAGE_BYTES: u64 = 50 * 1024 * 1024;

impl OrdinaryWorkLibrary {
    /// Read the exact imported Word original belonging to this revision. This
    /// does not authorize export or expose assets from another document.
    pub fn paper_word_original(&self, id: &str, revision: u64) -> Result<Option<(String, Vec<u8>)>> {
        use musebench_core::work::word_layout::{MIME, MAX_BYTES};
        let scope = self.current_asset_scope(id, revision)?;
        if scope._source.kind != "document" { return Err(Rejected); }
        let document: Value = serde_json::from_slice(&scope._source.snapshot.bytes)
            .map_err(|_| Compatibility)?;
        let mut originals = document["assets"].as_array().ok_or(Rejected)?.iter()
            .filter(|asset| asset["mediaType"] == MIME && asset["origin"] == "import");
        let Some(asset) = originals.next() else { return Ok(None); };
        if originals.next().is_some() { return Err(Rejected); }
        let key = asset["id"].as_str().ok_or(Rejected)?;
        let hash = asset["hash"].as_str().ok_or(Rejected)?;
        let record = scope.live(key, hash)?;
        if ["id", "hash", "mediaType", "bytes", "storageRef", "origin"].iter()
            .any(|field| record[*field] != asset[*field]) { return Err(Rejected); }
        let size = record["bytes"].as_u64().filter(|n| *n > 0 && *n <= MAX_BYTES as u64).ok_or(Rejected)?;
        let reference = record["storageRef"].as_str().ok_or(Rejected)?;
        let file = self.file(&format!("work/studio/assets/{id}/assets/{reference}"), MAX_BYTES)?;
        if file.bytes.len() as u64 != size || format!("{:x}", Sha256::digest(&file.bytes)) != hash {
            return Err(Rejected);
        }
        self.roots.revalidate()?;
        Ok(Some((hash.to_owned(), file.bytes)))
    }

    pub fn paper_image_thumbnails(
        &self,
        id: &str,
        revision: u64,
        page: usize,
    ) -> Result<(BTreeMap<String, Vec<u8>>, usize)> {
        let scope = self.current_asset_scope(id, revision)?;
        if scope._source.kind != "document" {
            return Err(Rejected);
        }
        let document: Value = serde_json::from_slice(&scope._source.snapshot.bytes)
            .map_err(|_| Compatibility)?;
        let pages = paginate(&document["data"]).map_err(|_| Compatibility)?;
        let blocks = pages.get(page).and_then(|sheet| sheet["blocks"].as_array())
            .ok_or(Rejected)?;
        let assets = document["assets"].as_array().ok_or(Rejected)?;
        let mut seen = BTreeSet::new();
        let mut previews = BTreeMap::new();
        let mut unavailable = 0;
        let mut remaining_bytes = PAGE_BYTES;
        let deadline = Instant::now() + Duration::from_secs(8);
        for key in blocks.iter().filter(|block| block["type"] == "image")
            .filter_map(|block| block["assetId"].as_str())
        {
            if !seen.insert(key) {
                continue;
            }
            if seen.len() > PAGE_ASSETS || Instant::now() >= deadline {
                unavailable += 1;
                continue;
            }
            let preview = (|| -> Result<Vec<u8>> {
                let asset = assets.iter().find(|record| record["id"] == key).ok_or(Rejected)?;
                let hash = asset["hash"].as_str().ok_or(Rejected)?;
                let record = scope.live(key, hash)?;
                if !matches!(record["mediaType"].as_str(), Some("image/png" | "image/jpeg" | "image/webp"))
                    || ["mediaType", "bytes", "storageRef"].iter().any(|field| record[*field] != asset[*field])
                {
                    return Err(Rejected);
                }
                let bytes = record["bytes"].as_u64()
                    .filter(|n| *n <= 25 * 1024 * 1024 && *n <= remaining_bytes).ok_or(Rejected)?;
                let reference = record["storageRef"].as_str().ok_or(Rejected)?;
                remaining_bytes -= bytes;
                let file = self.file(&format!("work/studio/assets/{id}/assets/{reference}"), 25 * 1024 * 1024)?;
                verified_raster_thumbnail(record, hash, file.bytes)
            })();
            match preview {
                Ok(png) => { previews.insert(key.to_owned(), png); }
                Err(_) => { unavailable += 1; }
            }
        }
        Ok((previews, unavailable))
    }
}
