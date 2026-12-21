use super::*;
use musebench_core::work::templates::{self, Catalog, Row};
use WorkSaveError::{Compatibility, Rejected, Unknown};
type Result<T> = std::result::Result<T, WorkSaveError>;
const SLOT: &str = "work/studio/templates/templates.json";
#[path="closed_work_template_preview.rs"]
mod preview;
pub use preview::TemplatePreview;
pub struct WorkTemplates {
    digest: Option<[u8; 32]>,
    catalog: Catalog,
}
impl WorkTemplates {
    pub fn rows(
        &self,
        query: &str,
        kind: Option<&str>,
        category: Option<&str>,
        favorites: bool,
    ) -> Vec<Row> {
        self.catalog.rows(query, kind, category, favorites)
    }
}
pub enum TemplateChange<'a> {
    Favorite {
        template: &'a str,
        value: bool,
    },
    Remove {
        template: &'a str,
    },
    Save {
        item: &'a str,
        revision: u64,
        title: &'a str,
        category: &'a str,
    },
}
impl OrdinaryWorkLibrary {
    fn template_snapshot(&self) -> Result<(Option<HeldBytes>, WorkTemplates)> {
        let held = match self.file(SLOT, templates::LIMIT) {
            Ok(f) => Some(f),
            Err(ProfileError::MissingEntry) => None,
            Err(e) => return Err(e.into()),
        };
        let bytes = held.as_ref().map(|h| h.bytes.as_slice());
        let catalog = Catalog::open(bytes).ok_or(Compatibility)?;
        let digest = bytes.map(|s| Sha256::digest(s).into());
        Ok((held, WorkTemplates { digest, catalog }))
    }
    pub fn work_templates(&self) -> Result<WorkTemplates> {
        self.roots.revalidate()?;
        Ok(self.template_snapshot()?.1)
    }
    fn checked_templates(
        &self,
        review: &WorkTemplates,
    ) -> Result<(Option<HeldBytes>, WorkTemplates)> {
        if self.write_unknown {
            return Err(Unknown);
        }
        let (held, catalog) = self.template_snapshot()?;
        if review.digest != catalog.digest {
            return Err(Rejected);
        }
        Ok((held, catalog))
    }
    pub fn modify_work_templates(
        &mut self,
        _package: &WorkPackage,
        review: &WorkTemplates,
        change: TemplateChange<'_>,
        current: impl Fn() -> bool,
    ) -> Result<WorkTemplates> {
        self.apply_template_change(review, change, &current)
    }
    pub fn create_from_work_template(
        &mut self,
        _package: &WorkPackage,
        review: &WorkTemplates,
        id: &str,
        title: Option<&str>,
        current: impl Fn() -> bool,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        self.create_template_copy(review, id, title, &current)
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_template_change(
        &mut self,
        review: &WorkTemplates,
        change: TemplateChange<'_>,
    ) -> Result<WorkTemplates> {
        self.apply_template_change(review, change, &|| true)
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_template_create(
        &mut self,
        review: &WorkTemplates,
        id: &str,
        title: Option<&str>,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        self.create_template_copy(review, id, title, &|| true)
    }
    fn apply_template_change(
        &mut self,
        review: &WorkTemplates,
        change: TemplateChange<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<WorkTemplates> {
        if !current() {
            return Err(Rejected);
        }
        let (old, mut state) = self.checked_templates(review)?;
        let source = match change {
            TemplateChange::Favorite { template, value } => {
                state.catalog.favorite(template, value).ok_or(Rejected)?;
                None
            }
            TemplateChange::Remove { template } => {
                state.catalog.remove(template).ok_or(Rejected)?;
                None
            }
            TemplateChange::Save {
                item,
                revision,
                title,
                category,
            } => {
                let source = self.current_revision(item, revision)?;
                let doc: serde_json::Value =
                    serde_json::from_slice(&source.snapshot.bytes).map_err(|_| Compatibility)?;
                state
                    .catalog
                    .save(&doc, title, category, &save::random_uuid()?, &save::utc())
                    .ok_or(Rejected)?;
                Some(source)
            }
        };
        let bytes = state.catalog.bytes().ok_or(Compatibility)?;
        // The profile-wide Work write lease only opens "work" for a Studio catalog.
        // Its nonce never becomes a project or a path component.
        let mut lease = self
            .roots
            .acquire_work_destinations(&save::random_uuid()?, true, false)?;
        let dirs = media::open_or_create_chain(&lease.held[0], &["studio", "templates"])?;
        let publication = media::publish_reviewed_catalog(
            &mut lease,
            &dirs,
            old,
            &bytes,
            current,
            super::super::work_publication::CatalogSlot::Templates,
        );
        drop(source);
        if publication.is_err() && lease.dispatched {
            lease.fence_unknown();
            self.write_unknown = true;
            return Err(Unknown);
        }
        let _held = publication?;
        // Readback alone does not prove the held owner and ancestry remained
        // valid through publication. Keep the lease fenced on uncertainty.
        if lease.confirm_verified_publication().is_err() {
            lease.fence_unknown();
            self.write_unknown = true;
            return Err(Unknown);
        }
        state.digest = Some(Sha256::digest(bytes).into());
        Ok(state)
    }
    fn create_template_copy(
        &mut self,
        review: &WorkTemplates,
        id: &str,
        title: Option<&str>,
        current: &impl Fn() -> bool,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        let (_held, state) = self.checked_templates(review)?;
        if !current() {
            return Err(Rejected);
        }
        let row = state.catalog.row(id).ok_or(Rejected)?;
        let doc = &row["document"];
        let assets = doc["assets"].as_array().ok_or(Compatibility)?;
        let project = if assets.is_empty() {
            let doc = templates::instantiate(row, title, &save::utc(), || save::random_uuid().ok())
                .ok_or(Compatibility)?;
            project_package::rebase::Project {
                report: None,
                versions: vec![doc],
                media: vec![],
            }
        } else {
            let source = doc["id"]
                .as_str()
                .filter(|s| work_item_uuid(s))
                .ok_or(Compatibility)?;
            self.copy_reviewed_data(
                source,
                doc.clone(),
                title.unwrap_or(doc["title"].as_str().ok_or(Compatibility)?),
                current,
            )?
        };
        self.create_transferred(&project, current)
    }
}
