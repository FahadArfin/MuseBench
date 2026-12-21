use super::*;

fn project_page_owner_matches<P, S: PartialEq>(
    expected_profile: &Arc<P>, profile: &Arc<P>, expected_generation: &str,
    generation: &str, expected_selection: &S, selection: &S,
) -> bool {
    Arc::ptr_eq(expected_profile, profile) && expected_generation == generation
        && expected_selection == selection
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn project_page_completion_rejects_replaced_owner() {
    let profile = Arc::new(());
    let replacement = Arc::new(());
    assert!(project_page_owner_matches(&profile, &profile, "v1", "v1", &Some("p"), &Some("p")));
    assert!(!project_page_owner_matches(&profile, &replacement, "v1", "v1", &Some("p"), &Some("p")));
    assert!(!project_page_owner_matches(&profile, &profile, "v1", "v2", &Some("p"), &Some("p")));
    assert!(!project_page_owner_matches(&profile, &profile, "v1", "v1", &Some("p"), &Some("q")));
}
#[derive(Clone, Deserialize)]
pub(super) struct ProjectPageInfo {
    pub(super) start: usize,
    pub(super) total: usize,
    revision: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProjectPage {
    projects: Vec<Project>,
    project_page: ProjectPageInfo,
}

impl Sidebar {
    pub(super) fn known_projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.iter().chain(self.project_focus.iter())
    }
    pub(super) fn install_project_page(&mut self, page: ProjectPage, focus: Option<&str>) {
        self.project_focus = focus
            .and_then(|id| self.known_projects().find(|p| p.id == id))
            .cloned()
            .filter(|p| !page.projects.iter().any(|row| row.id == p.id));
        self.projects = page.projects;
        self.project_page = (page.project_page.total > 100).then_some(page.project_page);
    }
}
impl OrdinaryStartupView {
    pub(super) fn project_page_controls<T: gpui::ParentElement>(
        &self,
        sidebar: T,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> T {
        let Some(page) = &self.saved.sidebar.project_page else {
            return sidebar;
        };
        let start = page.start;
        let end = start + self.saved.sidebar.projects.len();
        let mut controls = div().flex().gap_2();
        if start >= 100 {
            controls = controls.child(
                Button::new("ordinary.sidebar.projects.previous")
                    .label("Previous projects")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            this.show_project_page(start - 100, false, window, cx)
                        }),
                    ),
            );
        }
        if end < page.total {
            controls = controls.child(
                Button::new("ordinary.sidebar.projects.next")
                    .label("Next projects")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            this.show_project_page(end, false, window, cx)
                        }),
                    ),
            );
        }
        if self.project_page_changed {
            controls = controls.child(
                Button::new("ordinary.sidebar.projects.refresh")
                    .label("Refresh projects")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, window, cx| {
                            this.show_project_page(0, true, window, cx)
                        }),
                    ),
            );
        }
        sidebar
            .child(format!("Projects {}–{end} of {}", start + 1, page.total))
            .child(controls)
    }
    fn show_project_page(
        &mut self,
        offset: usize,
        refresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat_selection_busy() || self.closing {
            return;
        }
        let Some(page) = self.saved.sidebar.project_page.clone() else {
            return;
        };
        let selection = self.selected.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let generation = self.saved.generation.clone();
        self.loading = true;
        let read = cx.background_executor().spawn(async move {
            OrdinaryWorker::read_bootstrap_project_page(
                profile,
                None,
                offset,
                (!refresh).then_some(page.revision.as_str()),
                Instant::now() + READ_BUDGET,
            )
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value::<ProjectPage>(v).ok())
        });
        cx.spawn_in(window,async move|this,cx|{
            let page=read.await;
            let _=this.update_in(cx,|this,_,cx|{
                this.loading=false;
                if project_page_owner_matches(&expected_profile, &this.saved.profile, &generation,
                    &this.saved.generation, &selection, &this.selected) {
                    if let Some(page)=page{
                        this.saved.sidebar.install_project_page(page,selection.as_ref().map(|s|s.project_id.as_str()));
                        this.project_page_changed=false;
                    }else{
                        this.project_page_changed=true;
                        this.status="The saved project list changed. Refresh projects to read its current order.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
