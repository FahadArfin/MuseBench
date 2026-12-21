//! A bounded cache for the exact paper page returned by a Work request.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct PaperImages {
    page: Option<(String, u64, usize)>,
    images: BTreeMap<String, Arc<Image>>,
}

impl PaperImages {
    pub(super) fn new(id: String, revision: u64, number: usize, images: BTreeMap<String, Vec<u8>>) -> Self {
        Self {
            page: Some((id, revision, number)),
            images: images.into_iter().map(|(key, bytes)| {
                (key, Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
            }).collect(),
        }
    }

    pub(super) fn get(&self, id: &str, revision: u64, number: usize, asset: &str) -> Option<Arc<Image>> {
        let (item, rev, page) = self.page.as_ref()?;
        if item != id || *rev != revision || *page != number {
            return None;
        }
        self.images.get(asset).cloned()
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn paper_image_cache_only_exposes_the_returned_document_revision_and_page() {
    let images = BTreeMap::from([("picture".into(), vec![1, 2, 3])]);
    let cache = PaperImages::new("document-1".into(), 2, 3, images);
    assert!(cache.get("document-1", 2, 3, "picture").is_some());
    assert!(cache.get("document-2", 2, 3, "picture").is_none());
    assert!(cache.get("document-1", 1, 3, "picture").is_none());
    assert!(cache.get("document-1", 2, 4, "picture").is_none());
    assert!(cache.get("document-1", 2, 3, "missing").is_none());
}
