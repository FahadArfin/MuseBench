//! Profile-scoped, explicit review of protected project-text backups.
//! No source checkout, task or source-file write is required.
use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, ProjectRecoveryCopy};
use musebench_platform::ordinary_profile::{ProjectTextBackupReview, ProjectTextBackups};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Pane {
    token: Option<Arc<AtomicBool>>,
    profile: Option<Arc<OrdinaryProfile>>,
    generation: String,
    selected: Option<Selection>,
    active: Option<Selection>,
    listing: Option<Arc<ProjectTextBackups>>,
    review: Option<Arc<ProjectTextBackupReview>>,
    index: Option<usize>,
    page: usize,
    busy: bool,
    notice: String,
}
impl Pane {
    pub(super) fn private(&self) -> bool {
        self.listing.is_some() || self.review.is_some() || self.busy
    }
    pub(super) fn reset(&mut self) {
        if let Some(token) = self.token.take() {
            token.store(false, Ordering::Release);
        }
        *self = Self::default();
    }
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        self.token
            .as_ref()
            .is_some_and(|t| t.load(Ordering::Acquire))
            && self
                .profile
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &view.saved.profile))
            && self.generation == view.saved.generation
            && self.selected == view.selected
            && self.active == view.saved.sidebar.active
            && view.section == Section::Appearance
            && view.selected_settings_category() == Some("general")
            && !view.closing
            && !view.opening
    }
}
impl Drop for Pane {
    fn drop(&mut self) {
        if let Some(t) = self.token.take() {
            t.store(false, Ordering::Release);
        }
    }
}

pub(crate) fn preview(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut chars = text.chars();
    for c in chars.by_ref().take(1500) {
        if c == '\n' || c == '\t' {
            out.push(c);
        } else if c.is_control()
            || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
        {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    if chars.next().is_some() {
        out.push_str("\n[Preview truncated]");
    }
    if out.is_empty() {
        out.push_str("(empty)");
    }
    out
}
pub(crate) fn identity(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    for c in chars.by_ref().take(512) {
        if c.is_control()
            || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
        {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    if chars.next().is_some() {
        out.push_str(" [truncated]");
    }
    out
}
fn request_current(active: Option<&Arc<AtomicBool>>, expected: &Arc<AtomicBool>) -> bool {
    active.is_some_and(|t| Arc::ptr_eq(t, expected)) && expected.load(Ordering::Acquire)
}

impl OrdinaryStartupView {
    pub(crate) fn retire_stale_project_backups(&mut self) {
        let pane = &self.settings_routes.project_backups;
        if pane.token.is_some() && !pane.current(self) {
            self.settings_routes.project_backups.reset();
        }
    }

    fn inspect_project_backups(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Appearance
            || self.selected_settings_category() != Some("general")
            || self.busy()
            || self.closing
            || self.opening
            || !w.is_visible()
            || !w.is_window_active()
            || shortcuts::native_composition()
            || (self.settings_routes.project_backups.busy
                && self.settings_routes.project_backups.current(self))
        {
            return;
        }
        self.settings_routes.project_backups.reset();
        let profile = self.saved.profile.clone();
        let worker_profile = profile.clone();
        let token = Arc::new(AtomicBool::new(true));
        let pane = &mut self.settings_routes.project_backups;
        pane.token = Some(token.clone());
        pane.profile = Some(profile);
        pane.generation = self.saved.generation.clone();
        pane.selected = self.selected.clone();
        pane.active = self.saved.sidebar.active.clone();
        pane.busy = true;
        pane.notice = "Reading protected project text backups…".into();
        let job = cx.background_executor().spawn(async move {
            ProjectTextBackups::inspect(worker_profile, Instant::now() + Duration::from_secs(8))
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |view, cx| {
                let current = view.settings_routes.project_backups.current(view)
                    && request_current(view.settings_routes.project_backups.token.as_ref(), &token);
                if !current {
                    return;
                }
                let pane = &mut view.settings_routes.project_backups;
                pane.busy = false;
                match result {
                    Ok(list) => {
                        pane.listing = Some(Arc::new(list));
                        pane.notice.clear();
                    }
                    Err(_) => {
                        pane.notice =
                            "Protected backups could not be read. Check the profile and try again."
                                .into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn review_project_backup(
        &mut self,
        index: usize,
        page: usize,
        expected: &Arc<ProjectTextBackups>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !w.is_visible()
            || !w.is_window_active()
            || shortcuts::native_composition()
            || !self.settings_routes.project_backups.current(self)
            || self.settings_routes.project_backups.busy
        {
            return;
        }
        let pane = &mut self.settings_routes.project_backups;
        let Some(list) = pane.listing.clone() else {
            return;
        };
        if !Arc::ptr_eq(&list, expected)
            || pane.page != page
            || index / 8 != page
            || index >= list.entries().len()
        {
            return;
        }
        let Some(token) = pane.token.clone() else {
            return;
        };
        pane.busy = true;
        pane.notice = "Opening the selected protected backup…".into();
        let worker = list.clone();
        let job = cx
            .background_executor()
            .spawn(async move { worker.review(index, Instant::now() + Duration::from_secs(8)) });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |view, cx| {
                let pane = &view.settings_routes.project_backups;
                if !pane.current(view)
                    || !request_current(pane.token.as_ref(), &token)
                    || pane.listing.as_ref().is_none_or(|v| !Arc::ptr_eq(v, &list))
                {
                    return;
                }
                let pane = &mut view.settings_routes.project_backups;
                pane.busy = false;
                match result {
                    Ok(review) => {
                        pane.index = Some(index);
                        pane.review = Some(Arc::new(review));
                        pane.notice.clear();
                    }
                    Err(_) => pane.notice =
                        "This backup changed or is unavailable. Refresh the list before retrying."
                            .into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn export_project_backup(
        &mut self,
        replacement: bool,
        expected: &Arc<ProjectTextBackupReview>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !w.is_visible()
            || !w.is_window_active()
            || shortcuts::native_composition()
            || !self.settings_routes.project_backups.current(self)
            || self.settings_routes.project_backups.busy
        {
            return;
        }
        let pane = &self.settings_routes.project_backups;
        let (Some(review), Some(token)) = (pane.review.clone(), pane.token.clone()) else {
            return;
        };
        if !Arc::ptr_eq(&review, expected) {
            return;
        }
        let Ok(mut picker) = Chooser::<ProjectRecoveryCopy>::save_recovery(w, cx) else {
            self.settings_routes.project_backups.notice =
                "The destination picker could not open.".into();
            cx.notify();
            return;
        };
        self.settings_routes.project_backups.busy = true;
        self.settings_routes.project_backups.notice =
            "Choose a new .txt file for this exact reviewed copy.".into();
        cx.spawn_in(w,async move|view,cx|{
            let mut message="No export was confirmed.".to_owned();
            loop {
                let step=view.update_in(cx,|v,w,cx|{
                    let pane=&v.settings_routes.project_backups;
                    let current=pane.current(v) && request_current(pane.token.as_ref(),&token)
                        && pane.review.as_ref().is_some_and(|r|Arc::ptr_eq(r,&review));
                    picker.poll(current,w,cx)
                });
                match step {
                    Ok(Choice::Selected(destination,grant))=>{
                        let worker=review.clone();let alive=token.clone();
                        let result=cx.background_executor().spawn(async move {
                            worker.export(replacement,destination,Instant::now()+Duration::from_secs(12),
                                ||alive.load(Ordering::Acquire) && grant.is_current())
                        }).await;
                        message=match result {Ok(n)=>format!("Saved {n} exact {} bytes to the new text file.", if replacement {"replacement"} else {"original"}),
                            Err(_)=>"The export could not be confirmed. Check the chosen destination before retrying.".into()};
                        picker.finish();
                    }
                    Ok(Choice::Cancelled) if picker.failed()=>{
                        message="The selected destination could not be verified. Choose a new file and try again.".into();
                    }
                    Ok(Choice::Closed)|Err(_)=>break,
                    Ok(Choice::Pending|Choice::Cancelled)=>{}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _=view.update(cx,|view,cx|{
                let pane=&view.settings_routes.project_backups;
                if !pane.current(view) || !request_current(pane.token.as_ref(),&token)
                    || pane.review.as_ref().is_none_or(|r|!Arc::ptr_eq(r,&review)) {return;}
                let pane=&mut view.settings_routes.project_backups;pane.busy=false;pane.notice=message;cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(crate) fn project_backup_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.settings_routes.project_backups;
        let current = pane.current(self);
        let mut panel=div().flex().flex_col().gap_1()
            .child(div().id("ordinary.settings.project-backups.heading").role(Role::Heading).child("Protected project text backups"))
            .child("Review local backups without opening the original project. They may contain private source text. The current source file is not checked or changed.");
        if !current {
            return panel.child(
                Button::new("ordinary.settings.project-backups.open")
                    .label("Review protected project backups")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, w, cx| v.inspect_project_backups(w, cx)),
                    ),
            );
        }
        if !pane.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.settings.project-backups.status")
                    .role(Role::Status)
                    .child(pane.notice.clone()),
            );
        }
        if pane.busy {
            return panel.child("Keep this page open until the current operation finishes. Leaving cancels further steps; check the destination if an export was interrupted.");
        }
        if let (Some(list), Some(review), Some(index)) = (&pane.listing, &pane.review, pane.index) {
            let Some(entry) = list.entries().get(index) else {
                return panel;
            };
            let original_review = Arc::downgrade(review);
            let replacement_review = Arc::downgrade(review);
            let back_review = Arc::downgrade(review);
            panel=panel.child(format!("Backup {} · Project {} · {}",identity(entry.id()),identity(entry.project()),if entry.committed(){"saved undo"}else{"unconfirmed write"}))
                .child(format!("Recorded path: {}",identity(entry.path())))
                .child(format!("Recorded branch: {}",entry.branch().map(identity).unwrap_or_else(||"not recorded".into())))
                .child("Recorded identity may no longer match a current checkout. Export creates a separate unencrypted UTF-8 file with the exact protected bytes, including any BOM or line endings. No source file is overwritten.")
                .child(format!("Original · {} bytes",review.original().len()))
                .child(div().id("ordinary.settings.project-backups.original").role(Role::Group).aria_label("Original backup preview").max_h(px(160.)).overflow_y_scroll().child(preview(review.original())))
                .child(format!("Replacement · {} bytes",review.replacement().len()))
                .child(div().id("ordinary.settings.project-backups.replacement").role(Role::Group).aria_label("Replacement backup preview").max_h(px(160.)).overflow_y_scroll().child(preview(review.replacement())))
                .child(Button::new("ordinary.settings.project-backups.export-original").label("Save exact original as new .txt")
                    .on_activate(busy,cx.listener(move|v,_,w,cx|{if let Some(review)=original_review.upgrade(){v.export_project_backup(false,&review,w,cx)}})))
                .child(Button::new("ordinary.settings.project-backups.export-replacement").label("Save exact replacement as new .txt")
                    .on_activate(busy,cx.listener(move|v,_,w,cx|{if let Some(review)=replacement_review.upgrade(){v.export_project_backup(true,&review,w,cx)}})))
                .child(Button::new("ordinary.settings.project-backups.back").label("Back to backup list")
                    .on_activate(busy,cx.listener(move|v,_,w,cx|{if !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !v.settings_routes.project_backups.current(v) || v.settings_routes.project_backups.busy || back_review.upgrade().is_none_or(|expected| v.settings_routes.project_backups.review.as_ref().is_none_or(|r| !Arc::ptr_eq(r,&expected))) {return;} let p=&mut v.settings_routes.project_backups;p.review=None;p.index=None;p.notice.clear();cx.notify();})));
        } else if let Some(list) = &pane.listing {
            panel = panel.child(format!(
                "{} reviewable · {} unavailable · {} legacy without provable profile binding",
                list.entries().len(),
                list.unavailable(),
                list.legacy()
            ));
            if list.legacy() > 0 {
                panel=panel.child("To link a legacy backup, open the original project and review the backup beside its unchanged file. Keep the original profile and recovery data until the link is confirmed.");
            }
            let start = pane
                .page
                .saturating_mul(8)
                .min(list.entries().len().saturating_sub(1) / 8 * 8);
            let row_page = pane.page;
            for (index, entry) in list.entries().iter().enumerate().skip(start).take(8) {
                let label = format!(
                    "Review backup {} · {} · {}",
                    identity(entry.id()),
                    identity(entry.path()),
                    if entry.committed() {
                        "saved undo"
                    } else {
                        "unconfirmed write"
                    }
                );
                let expected_list = list.clone();
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.settings.project-backups.row.{index}"
                    )))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            v.review_project_backup(index, row_page, &expected_list, w, cx)
                        }),
                    ),
                );
            }
            let page = pane.page;
            let previous_list = list.clone();
            let next_list = list.clone();
            if page > 0 {
                panel = panel.child(
                    Button::new("ordinary.settings.project-backups.previous")
                        .label("Previous backups")
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, w, cx| {
                                if !w.is_visible()
                                    || !w.is_window_active()
                                    || shortcuts::native_composition()
                                    || !v.settings_routes.project_backups.current(v)
                                    || v.settings_routes.project_backups.busy
                                    || v.settings_routes
                                        .project_backups
                                        .listing
                                        .as_ref()
                                        .is_none_or(|r| !Arc::ptr_eq(r, &previous_list))
                                {
                                    return;
                                }
                                let p = &mut v.settings_routes.project_backups;
                                if p.page == page {
                                    p.page -= 1;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            if start + 8 < list.entries().len() {
                panel = panel.child(
                    Button::new("ordinary.settings.project-backups.next")
                        .label("More backups")
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, w, cx| {
                                if !w.is_visible()
                                    || !w.is_window_active()
                                    || shortcuts::native_composition()
                                    || !v.settings_routes.project_backups.current(v)
                                    || v.settings_routes.project_backups.busy
                                    || v.settings_routes
                                        .project_backups
                                        .listing
                                        .as_ref()
                                        .is_none_or(|r| !Arc::ptr_eq(r, &next_list))
                                {
                                    return;
                                }
                                let p = &mut v.settings_routes.project_backups;
                                if p.page == page {
                                    p.page += 1;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            panel = panel.child(
                Button::new("ordinary.settings.project-backups.refresh")
                    .label("Refresh backup list")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, w, cx| v.inspect_project_backups(w, cx)),
                    ),
            );
        } else {
            panel = panel.child(
                Button::new("ordinary.settings.project-backups.retry")
                    .label("Retry backup review")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, w, cx| v.inspect_project_backups(w, cx)),
                    ),
            );
        }
        let close_token = pane.token.clone();
        panel.child(
            Button::new("ordinary.settings.project-backups.close")
                .label("Close backup review")
                .on_activate(
                    busy,
                    cx.listener(move |v, _, w, cx| {
                        if !w.is_visible()
                            || !w.is_window_active()
                            || shortcuts::native_composition()
                            || !v.settings_routes.project_backups.current(v)
                            || v.settings_routes.project_backups.busy
                            || close_token.as_ref().is_none_or(|t| {
                                !request_current(
                                    v.settings_routes.project_backups.token.as_ref(),
                                    t,
                                )
                            })
                        {
                            return;
                        }
                        v.settings_routes.project_backups.reset();
                        cx.notify();
                    }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn bounded_preview_exposes_control_characters_and_truncation() {
        assert!(preview(b"\xef\xbb\xbfa\r\nb").contains("\\u{feff}a\\r\nb"));
        assert!(preview("x".repeat(1501).as_bytes()).ends_with("[Preview truncated]"));
        assert!(!identity("a\u{202e}b").contains('\u{202e}'));
    }
}
