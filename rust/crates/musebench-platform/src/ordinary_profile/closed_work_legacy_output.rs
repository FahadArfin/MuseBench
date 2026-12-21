use musebench_core::work::legacy_output::{Format as RenderFormat, Render};
impl OrdinaryWorkLibrary {
    /// Render from the reviewed source and write only through the held save-dialog grant.
    pub fn export_legacy_rendered(
        &self,
        _package: &WorkPackage,
        id: &str,
        digest: [u8; 32],
        format: RenderFormat,
        dark: bool,
        file: &mut File,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Render) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<usize, WorkSaveError> {
        self.rendered_to_file(id, digest, format, dark, file, current, paint)
    }
    pub(in super::super) fn rendered_to_file(
        &self,
        id: &str,
        digest: [u8; 32],
        format: RenderFormat,
        dark: bool,
        file: &mut File,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Render) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<usize, WorkSaveError> {
        if self.write_unknown
            || !current()
            || self.legacy_selection.as_ref() != Some(&(id.into(), digest))
        {
            return Err(WorkSaveError::Rejected);
        }
        let held = self.held_legacy(id)?;
        let bytes =
            js_stringify(held.artifact.value()).map_err(|_| WorkSaveError::Compatibility)?;
        if <[u8; 32]>::from(Sha256::digest(bytes.as_bytes())) != digest {
            return Err(WorkSaveError::Rejected);
        }
        let manifest: serde_json::Value =
            serde_json::from_slice(&held._manifest.bytes).map_err(|_| WorkSaveError::Rejected)?;
        let row = manifest["items"]
            .as_array()
            .and_then(|r| r.iter().find(|v| v["item"]["id"] == id))
            .ok_or(WorkSaveError::Rejected)?;
        let updated = row["artifactUpdatedAt"].as_str().map(str::to_owned);
        let nonce = super::save::random_uuid()?.replace('-', "");
        let source = Render::prepare(&held.artifact, format, dark, updated, &nonce)
            .ok_or(WorkSaveError::Compatibility)?;
        let output = if format == RenderFormat::Html {
            source.html.into_bytes()
        } else {
            paint(&source)?
        };
        if output.len() > 128 * 1024 * 1024 || !format.accepts(&output) || !current() {
            return Err(WorkSaveError::Rejected);
        }
        self.publish_selected_bytes(&output, file, current)
    }
}
