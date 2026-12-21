//! Load one original at a time, only for rows on the current media page.
use super::*;
use std::{cell::Cell, collections::BTreeMap};

type Key = (String, String);

pub(super) fn inline_image(row: &WorkAssetRow) -> bool {
    !row.missing && row.bytes <= 25 * 1024 * 1024
        && matches!(row.media_type.as_str(), "image/png" | "image/jpeg" | "image/webp")
}

#[derive(Default)]
pub(super) struct Thumbnails {
    session: Arc<()>,
    loading: Cell<bool>,
    // Cache failures, too. A broken original must not trigger a render loop.
    tiles: BTreeMap<Key, Option<Arc<Image>>>,
}

fn pending(page: &[(usize, &WorkAssetRow)], tiles: &BTreeMap<Key, Option<Arc<Image>>>) -> Option<Key> {
    page.iter().take(8)
        .filter(|(_, row)| inline_image(row))
        .map(|(_, row)| (row.id.clone(), row.hash.clone()))
        .find(|key| !tiles.contains_key(key))
}

impl Thumbnails {
    pub(super) fn clear(&mut self) {
        self.tiles.clear();
    }

    pub(super) fn refresh(&mut self, key: &Key, value: Option<Arc<Image>>) {
        if let Some(slot) = self.tiles.get_mut(key) { *slot = value; }
    }

    pub(super) fn tile(&self, key: &Key, index: usize, name: &str) -> Stateful<Div> {
        let frame = div().id(("work.assets.thumbnail", index))
            .w(px(96.)).h(px(72.)).flex().items_center().justify_center();
        match self.tiles.get(key) {
            Some(Some(image)) => frame.aria_label(format!("Thumbnail of {name}"))
                .child(img(image.clone()).w(px(96.)).h(px(72.)).object_fit(ObjectFit::Contain)),
            Some(None) => frame.aria_label(format!("Preview unavailable for {name}"))
                .text_sm().child("Unavailable"),
            None => frame.aria_label(format!("Loading {name}")).text_sm().child("Loading…"),
        }
    }

    pub(super) fn schedule(&self, page: &[(usize, &WorkAssetRow)], cx: &mut Context<OrdinaryStartupView>) {
        if self.loading.get() { return; }
        let Some(key) = pending(page, &self.tiles) else { return; };
        self.loading.set(true);
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Some((generation, id, rev, task))) = this.update(cx, |view, cx| {
                let work = &view.work;
                let browser = work.media_sources.as_ref()?;
                if !Arc::ptr_eq(&session, &browser.thumbnails.session) { return None; }
                if work.busy || work.fenced || browser.editing() || !browser.visible(&key.0, &key.1, cx) {
                    browser.thumbnails.loading.set(false);
                    cx.notify();
                    return None;
                }
                let Some((id, rev, _)) = work.selected.as_ref() else {
                    browser.thumbnails.loading.set(false);
                    cx.notify();
                    return None;
                };
                let owner = work.owner.clone();
                let (project, revision, target) = (id.clone(), *rev, key.clone());
                let task = cx.background_executor().spawn(async move {
                    owner.lock().map_err(|_| WorkSaveError::Rejected)?
                        .as_ref().ok_or(WorkSaveError::Rejected)?
                        .managed_asset_thumbnail(&project, revision, &target.0, &target.1)
                });
                Some((work.generation, id.clone(), *rev, task))
            }) else { return; };
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let work = &mut view.work;
                let Some(browser) = &mut work.media_sources else { return; };
                if !Arc::ptr_eq(&session, &browser.thumbnails.session) { return; }
                browser.thumbnails.loading.set(false);
                if work.generation == generation && !work.busy && !work.fenced && !browser.editing()
                    && work.selected.as_ref().is_some_and(|(item, revision, _)| item == &id && *revision == rev)
                    && browser.visible(&key.0, &key.1, cx)
                {
                    let visible: Vec<_> = browser.filtered(cx).into_iter().skip(browser.offset).take(8)
                        .map(|(_, row)| (row.id.clone(), row.hash.clone())).collect();
                    browser.thumbnails.tiles.retain(|item, _| visible.contains(item));
                    let image = result.ok().map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
                    browser.thumbnails.tiles.insert(key, image);
                }
                cx.notify();
            });
        }).detach();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn work_asset_thumbnail_limits_rows_and_distinguishes_relinked_assets() {
    let mut rows: Vec<_> = (0..9).map(|i| WorkAssetRow {
        id: format!("asset-{i}"), hash: "a".repeat(64), name: format!("{i}.png"),
        media_type: "image/png".into(), bytes: 100, size: Some((1, 1)),
        insert_first_document_image: false, favorite: false, recent: String::new(),
        uses: 0, missing: false,
    }).collect();
    rows[0].missing = true;
    rows[1].media_type = "video/mp4".into();
    rows[2].bytes = 25 * 1024 * 1024 + 1;
    let mut tiles = BTreeMap::new();
    for i in 3..8 {
        let page: Vec<_> = rows.iter().enumerate().collect();
        let key = pending(&page, &tiles).unwrap();
        assert_eq!(key.0, format!("asset-{i}"));
        tiles.insert(key, None);
    }
    assert!(pending(&rows.iter().enumerate().collect::<Vec<_>>(), &tiles).is_none());
    rows[5].hash = "b".repeat(64);
    assert_eq!(pending(&rows.iter().enumerate().collect::<Vec<_>>(), &tiles),
        Some(("asset-5".into(), "b".repeat(64))));
}
