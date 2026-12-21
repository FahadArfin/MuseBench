//! Ordinary Work browser options are part of the issued cursor's scope.
//! Other pickers keep their own search fields and manifest order.
use super::*;
use musebench_core::history_find::js_lowercase;

impl OrdinaryWorkLibrary {
    /// Compare the bounded manifest without changing issued cursors or editor ownership.
    /// A changed digest still needs the normal, fully validated browse operation.
    pub fn browse_manifest_changed(&self) -> Result<bool, ProfileError> {
        let Some(catalog) = &self.catalog else { return Ok(true); };
        if !matches!(catalog.scope, LibraryScope::Browse { .. }) { return Ok(true); }
        let file = self.manifest_file()?;
        let bytes = file.as_ref().map(|file| file.bytes.as_slice())
            .unwrap_or(br#"{"version":1,"items":[]}"#);
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        Ok(hash != catalog.hash)
    }

    pub fn browse_work_page(
        &mut self,
        query: &str,
        kind: Option<&str>,
        by_title: bool,
        cursor: Option<&str>,
        visible: &BTreeSet<String>,
    ) -> Result<WorkLibraryPage, ProfileError> {
        if kind.is_some_and(|name| !matches!(name,
            "design" | "image" | "slides" | "document" | "video" | "motion" | "dashboard"))
            || visible.len() > 450 || cursor.is_none() && !visible.is_empty()
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.legacy_selection = None;
        let scope = LibraryScope::Browse { kind: kind.map(str::to_owned), by_title };
        self.list_retaining(query, scope, cursor, cursor.map(|_| visible), None)
    }
}

impl LibraryScope {
    pub(super) fn page_items(
        &self, mut items: Vec<WorkLibraryItem>, query: &str, start: usize,
    ) -> (Vec<WorkLibraryItem>, bool) {
        let search = match self {
            Self::Work(_) => query.to_lowercase(),
            Self::Browse { .. } => js_lowercase(query),
            Self::SpacePublisher => js_lowercase(query.trim_matches(musebench_core::work::document::js_whitespace)),
        };
        // The manifest already orders by most recent edit, with a stable ID tie
        // break. Apply the optional title order to all matches before paging.
        items.retain(|row| self.accepts(row, &search));
        if matches!(self, Self::Browse { by_title: true, .. }) {
            items.sort_by_cached_key(|row| js_lowercase(&row.title));
        }
        let more = items.len() > start.saturating_add(50);
        (items.into_iter().skip(start).take(50).collect(), more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_browser_filters_and_sorts_the_whole_thousand_item_library_before_paging() {
        let rows: Vec<_> = (0..1000).rev().map(|n| WorkLibraryItem {
            id: format!("item-{n}"), project_id: "project".into(),
            title: format!("{} {n:04}", if n % 4 == 0 { "Brief" } else { "brief" }),
            kind: if n % 2 == 0 { "document" } else { "slides" }.into(),
            team: if n % 3 == 0 { "sales" } else { "marketing" }.into(),
            created_at: String::new(), updated_at: String::new(), demo: false,
            document_revision: Some(1),
        }).collect();
        let scope = LibraryScope::Browse { kind: Some("document".into()), by_title: true };
        let mut found = Vec::new();
        for start in [0, 50, 100, 150] {
            let (page, more) = scope.page_items(rows.clone(), "DOCUMENT SaLeS", start);
            assert_eq!(more, start != 150);
            found.extend(page.into_iter().map(|item| item.id));
        }
        let expected: Vec<_> = (0..1000).step_by(6).map(|n| format!("item-{n}")).collect();
        assert_eq!(found, expected);
        let recent = LibraryScope::Browse { kind: None, by_title: false };
        assert_eq!(recent.page_items(rows.clone(), "brief", 0).0[0].id, "item-999");
        assert_eq!(recent.page_items(rows.clone(), "slides", 450).0.len(), 50);
        assert!(!recent.page_items(rows.clone(), "slides", 450).1);
        assert!(LibraryScope::Work(None).page_items(rows.clone(), "sales", 0).0.is_empty());
        assert!(LibraryScope::SpacePublisher.page_items(rows, "", 0).0.is_empty());
    }
}
