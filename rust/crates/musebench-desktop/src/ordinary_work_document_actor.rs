use super::*;
use musebench_core::{protocol::Revision, work::document_preview::NOTICE};
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Grant {
    token: String,
    item_id: String,
    library_revision: Revision,
    document_revision: u64,
    sha256: String,
    bytes: u64,
    page_index: usize,
    paragraph_page: usize,
}
impl Lane {
    fn document_frame(
        &mut self,
        params: Value,
        deadline: Instant,
    ) -> Result<Option<Value>, HostError> {
        if self.late_work.is_some() || self.shutting_down || Instant::now() >= deadline {
            return Ok(None);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-work-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":id,"params":params}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = match self.receive(deadline) {
            Ok(value) => value,
            Err(_) if Instant::now() >= deadline => {
                self.late_work = Some((id, false));
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-work-response"
            || raw["generation"] != self.generation
            || raw["requestId"] != id
        {
            return Err(HostError::UnknownOutcome);
        }
        if raw.as_object().is_none_or(|o| o.len() != 5) || raw.get("error").is_some() {
            return Ok(None);
        }
        Ok(raw.get("result").cloned())
    }
    pub(super) fn selected_work_preview(
        &mut self,
        params: Value,
        id: &str,
        library: Revision,
        revision: Option<u64>,
        deadline: Instant,
    ) -> Result<Option<Value>, HostError> {
        let Some(mut result) = self.document_frame(params, deadline)? else {
            return Ok(None);
        };
        let Some(grant) = result.get_mut("nativeDocument") else {
            return Ok(Some(result));
        };
        let Ok(grant) = serde_json::from_value::<Grant>(grant.take()) else {
            return Ok(None);
        };
        if grant.item_id != id
            || grant.library_revision != library
            || Some(grant.document_revision) != revision
            || !musebench_core::protocol::valid_identifier(&grant.token)
        {
            return Ok(None);
        }
        let Ok(page) = self.worker.saved_document_page(
            id,
            grant.document_revision,
            &grant.sha256,
            grant.bytes,
            grant.page_index,
            grant.paragraph_page,
        ) else {
            return Ok(None);
        };
        let Some(page) = page else {
            if grant.page_index != 0 || grant.paragraph_page != 0 {
                return Ok(None);
            }
            return self.document_frame(
                json!({"operation":"finish-document","token":grant.token,"retainedPreview":true}),
                deadline,
            );
        };
        // The source rechecks the pointer, manifest, selection and live grant, then
        // issues cursors and binds the displayed paragraphs to the existing editor.
        let Some(mut result)=self.document_frame(json!({"operation":"finish-document","token":grant.token,
            "moreText":page.more_text,"moreParagraphs":page.more_paragraphs,"editableParagraphs":page.editable}),deadline)? else{return Ok(None)};
        if !result.is_object()
            || result["itemId"] != id
            || result["libraryRevision"] != json!(library)
            || result["documentRevision"] != grant.document_revision
        {
            return Ok(None);
        }
        result["text"] = Value::String(page.text);
        result["notice"] = json!(NOTICE);
        result["editableParagraphs"] = json!(page.editable);
        Ok(Some(result))
    }
}
