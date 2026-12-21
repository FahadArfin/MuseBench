use super::super::draft_files;
use super::super::DraftFileRow;

pub struct PrimaryFilePage {
    review: PrimaryDraftReview,
    rows: Vec<DraftFileRow>,
    pub offset: usize,
    pub has_more: bool,
}
impl PrimaryFilePage {
    pub fn rows(&self) -> &[DraftFileRow] {
        &self.rows
    }
}
impl PrimaryDraftReview {
    pub fn selected_files(&self) -> Result<Vec<DraftFileRow>> {
        draft_files::references(&self.value)
    }
}
impl OrdinaryMspSession {
    pub fn primary_file_page(
        &self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        query: &str,
        offset: usize,
        deadline: Instant,
    ) -> Result<PrimaryFilePage> {
        draft_files::check_page(query, offset)?;
        let current = self.review_primary_draft(peer, deadline)?;
        if !self.matches_primary(review)
            || current.raw != review.raw
            || current.value != review.value
        {
            return Err(Stale);
        }
        let saved = current.selected_files()?;
        if saved.len() >= 8 {
            return Err(Unsupported);
        }
        let query = query.trim().to_lowercase();
        let (rows, has_more) = exec_turn::draft_file_snapshot(
            &self.source.roots,
            self.workspace_root(),
            &[],
            deadline,
            |files, verify| {
                let page = draft_files::eligible_files(files, &query, &saved, offset)?;
                verify()?;
                Ok(page)
            },
        )?;
        self.selected_primary(peer, deadline)?;
        Ok(PrimaryFilePage {
            review: current,
            rows,
            has_more,
            offset,
        })
    }
    pub fn attach_primary_file(
        &mut self,
        peer: &InteractiveMspSession,
        page: &PrimaryFilePage,
        index: usize,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        let row = page.rows.get(index).ok_or(Unsupported)?;
        let mut refs = page.review.selected_files()?;
        if refs.len() >= 8
            || refs
                .iter()
                .any(|r| r.path.to_lowercase() == row.path.to_lowercase())
        {
            return Err(Stale);
        }
        refs.push(row.clone());
        let mut next = page.review.value.clone();
        next["files"] = serde_json::to_value(&refs).map_err(|_| Unsupported)?;
        let roots = self.source.roots.clone();
        let root = self.workspace_root().to_owned();
        exec_turn::draft_file_snapshot(&roots, &root, &refs, deadline, |_, verify| {
            self.replace_primary_media(
                peer,
                &page.review,
                next,
                None,
                || verify().is_ok(),
                deadline,
            )
        })
    }
    pub fn remove_primary_file(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        index: usize,
        row: &DraftFileRow,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        let mut refs = review.selected_files()?;
        if refs.get(index) != Some(row) {
            return Err(Stale);
        }
        refs.remove(index);
        let mut next = review.value.clone();
        next["files"] = serde_json::to_value(refs).map_err(|_| Unsupported)?;
        self.replace_primary_media(peer, review, next, None, || true, deadline)
    }
}
