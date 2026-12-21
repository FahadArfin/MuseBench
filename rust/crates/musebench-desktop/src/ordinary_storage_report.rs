use super::*;
use musebench_platform::ordinary_profile::{StorageCount, StorageReport};

#[derive(Default)]
pub(super) struct Pane {
    snapshot: Snapshot,
    order: Order,
    expanded: Option<usize>,
}

#[derive(Default)]
enum Snapshot {
    #[default]
    Idle,
    Reading,
    Failed,
    Ready(Box<StorageReport>),
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Order {
    #[default]
    Allocated,
    Logical,
    Files,
    Name,
}

// Keep the source index with each row. Expanding a category then changing
// order must never move the detail display to another category.
fn ordered(
    report: &StorageReport,
    order: Order,
) -> Vec<(usize, &'static str, &'static str, &StorageCount)> {
    let mut rows: Vec<_> = report
        .rows()
        .enumerate()
        .map(|(index, (label, reason, count))| (index, label, reason, count))
        .collect();
    rows.sort_by(|(_, a, _, left), (_, b, _, right)| {
        match order {
            Order::Allocated => right.allocated.cmp(&left.allocated),
            Order::Logical => right.logical.cmp(&left.logical),
            Order::Files => right.files.cmp(&left.files),
            Order::Name => a.cmp(b),
        }
        .then_with(|| a.cmp(b))
    });
    rows
}

fn footprint(part: u128, total: u128) -> String {
    if total == 0 {
        return format!("{part} B");
    }
    let percent = 100.0 * part as f64 / total as f64;
    let share = if part > 0 && percent < 0.1 {
        "<0.1%".to_owned()
    } else {
        format!("{percent:.1}%")
    };
    format!("{part} B ({share} of measured total)")
}

fn size(bytes: u128) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let (unit, divisor) = if bytes >= 1 << 30 {
        ("GiB", 1 << 30)
    } else if bytes >= 1 << 20 {
        ("MiB", 1 << 20)
    } else {
        ("KiB", 1024)
    };
    format!("{:.2} {unit}", bytes as f64 / divisor as f64)
}

fn summary(count: &StorageCount) -> String {
    let mut text = format!(
        "{} files · {} logical · {} allocated",
        count.files,
        size(count.logical),
        size(count.allocated)
    );
    if count.unknown != 0 {
        text.push_str(&format!(
            " known · allocation unknown for {} files",
            count.unknown
        ));
    }
    if count.shared != 0 {
        text.push_str(&format!(" · {} shared entries excluded", count.shared));
    }
    text
}

impl OrdinaryStartupView {
    fn read_storage(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.closing
            || self.selected_settings_category() != Some("general")
            || matches!(self.appearance.storage.snapshot, Snapshot::Reading)
        {
            return;
        }
        let profile = self.saved.profile.clone();
        let source = profile.clone();
        self.appearance.storage.expanded = None;
        self.appearance.storage.snapshot = Snapshot::Reading;
        let job = cx
            .background_executor()
            .spawn(async move { source.storage_report() });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                if !Arc::ptr_eq(&profile, &view.saved.profile) || view.closing {
                    return;
                }
                view.appearance.storage.snapshot = match result {
                    Ok(report) => Snapshot::Ready(Box::new(report)),
                    Err(_) => Snapshot::Failed,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn storage_panel(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.appearance.storage;
        let state = &pane.snapshot;
        let mut panel=div().flex().flex_col().gap_1().flex_shrink_0().p_2().rounded_md()
            .border_1().border_color(cx.theme().border)
            .child(div().id("ordinary.storage.heading").role(Role::Heading).child("Local storage"))
            .child("Profile data only. Project folders and caches are excluded.")
            .child(Button::new("ordinary.storage.review").accessibility_id("ordinary.storage.review")
                .label(match state {Snapshot::Reading=>"Checking storage…",Snapshot::Ready(_)=>"Refresh storage report",Snapshot::Failed=>"Retry storage report",Snapshot::Idle=>"Review storage"})
                .on_activate(busy || matches!(state,Snapshot::Reading),cx.listener(|v,_,w,cx|v.read_storage(w,cx))));
        let status = match state {
            Snapshot::Idle => return panel,
            Snapshot::Reading => "Checking local file sizes…".into(),
            Snapshot::Failed => {
                "The active profile could not be verified. Retry when the profile is ready.".into()
            }
            Snapshot::Ready(report) => {
                let prefix = if report.limited || report.unavailable > 0 {
                    "Partial snapshot"
                } else {
                    "Last snapshot"
                };
                format!("{prefix} · {}", summary(&report.total))
            }
        };
        panel = panel.child(
            div()
                .id("ordinary.storage.status")
                .role(Role::Status)
                .aria_label(status.clone())
                .child(status),
        );
        if let Snapshot::Ready(report) = state {
            panel=panel.child("Logical size measures file length. Allocated size counts known disk space. Shared hard links are protected and excluded from both totals.")
                .child("All measured files are protected. Verified reclaimable space is 0 B. Age alone cannot confirm a file is unused.");
            let mut sort = div().id("ordinary.storage.sort").role(Role::Group)
                .aria_label("Sort storage categories").flex().flex_wrap().gap_1();
            for (key, title, order) in [
                ("ordinary.storage.sort.allocated", "Known disk space ↓", Order::Allocated),
                ("ordinary.storage.sort.logical", "Logical size ↓", Order::Logical),
                ("ordinary.storage.sort.files", "File count ↓", Order::Files),
                ("ordinary.storage.sort.name", "Category A–Z", Order::Name),
            ] {
                let selected = pane.order == order;
                sort = sort.child(Button::new(key).accessibility_id(key).label(title)
                    .selected(selected).toggled(selected)
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if v.closing || v.selected_settings_category() != Some("general")
                            || !matches!(v.appearance.storage.snapshot, Snapshot::Ready(_)) { return; }
                        v.appearance.storage.order = order;
                        cx.notify();
                    })));
            }
            panel = panel.child(sort);
            if report.total.unknown > 0 && pane.order == Order::Allocated {
                panel = panel.child("Only measured allocations determine this order. Files with unknown allocation may change the ranking.");
            }
            for (index, label, reason, count) in ordered(report, pane.order) {
                let expanded = pane.expanded == Some(index);
                let title = if expanded { "Hide details" } else { "Details" };
                let details = Button::new(("ordinary.storage.details", index))
                    .accessibility_id(format!("ordinary.storage.details.{index}"))
                    .label(format!("{title} · {label}"))
                    .toggled(expanded)
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if v.closing || v.selected_settings_category() != Some("general") { return; }
                        let state = &mut v.appearance.storage;
                        if !matches!(state.snapshot, Snapshot::Ready(_)) { return; }
                        state.expanded = (!expanded).then_some(index);
                        cx.notify();
                    }));
                let mut row = div().id(("ordinary.storage.group", index))
                    .role(Role::Group).aria_label(label).flex().flex_col().py_1().gap_1()
                    .child(div().flex().flex_wrap().gap_2().items_center()
                        .child(details).child(summary(count)))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(reason));
                if expanded {
                    let known_files = count.files.saturating_sub(count.unknown);
                    row = row.child(div().id(("ordinary.storage.footprint", index))
                        .role(Role::Group).aria_label(format!("{label} footprint"))
                        .flex().flex_col().gap_1().p_2().border_1().border_color(cx.theme().border)
                        .child(format!("Known disk space · {}", footprint(count.allocated, report.total.allocated)))
                        .child(format!("Logical size · {}", footprint(count.logical, report.total.logical)))
                        .child(format!("Allocation measured for {known_files} of {} files · {} shared entries excluded",
                            count.files, count.shared)));
                }
                panel = panel.child(row);
            }
            panel=panel.child(format!("{} entries outside scope or skipped as links or cloud placeholders. {} entries unavailable. A skipped folder may contain more files.",report.excluded,report.unavailable));
            if report.limited {
                panel=panel.child("A scan limit was reached. Each review checks up to 12,000 entries and 10 folder levels, with an 8-second time budget.");
            }
        }
        panel
    }
}

#[cfg(test)]
mod storage_order_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn storage_order_keeps_category_identity_and_counts_only_known_allocations() {
        let mut report = StorageReport::default();
        for (index, logical, allocated, files, unknown) in [
            (0usize, 9000, 0, 1, 1),
            (1, 8000, 4096, 5, 0),
            (2, 6000, 4096, 2, 1),
        ] {
            let count = &mut report.groups[index];
            count.logical = logical;
            count.allocated = allocated;
            count.files = files;
            count.unknown = unknown;
        }
        let ids = |order| ordered(&report, order).into_iter().map(|row| row.0).collect::<Vec<_>>();
        assert_eq!(&ids(Order::Allocated)[..2], &[2, 1]);
        assert_eq!(&ids(Order::Logical)[..3], &[0, 1, 2]);
        assert_eq!(&ids(Order::Files)[..3], &[1, 2, 0]);
        assert_eq!(ids(Order::Name).len(), report.groups.len());
        assert_eq!(ids(Order::Name)[0], 0);
        assert_eq!(report.groups[0].unknown, 1);
    }

    #[core::prelude::v1::test]
    fn storage_order_shares_use_measured_bytes_and_handle_empty_totals() {
        assert_eq!(footprint(0, 0), "0 B");
        assert_eq!(footprint(1, 2000), "1 B (<0.1% of measured total)");
        assert_eq!(footprint(1024, 4096), "1024 B (25.0% of measured total)");
    }
}
