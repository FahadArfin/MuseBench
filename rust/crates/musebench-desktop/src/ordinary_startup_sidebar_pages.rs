use super::*;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PageInfo {
    pub(super) project_id: String,
    pub(super) start: usize,
    pub(super) total: usize,
    #[serde(rename = "revision")]
    _revision: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Page {
    pub(super) tasks: Vec<TaskRow>,
    pub(super) chat_page: PageInfo,
}

impl Sidebar {
    pub(super) fn known_tasks(&self) -> impl Iterator<Item = &TaskRow> {
        self.tasks.iter().chain(self.focus.iter())
    }
    pub(super) fn replace_visible_tasks(&mut self, page: Page, keep: Option<&str>) {
        let selected = keep
            .and_then(|id| self.known_tasks().find(|r| r.id == id))
            .cloned()
            .filter(|r| {
                r.project_id == page.chat_page.project_id
                    && !page.tasks.iter().any(|n| n.id == r.id)
            });
        self.focus = selected;
        self.tasks = page.tasks;
        self.chat_page = (page.chat_page.total > 100).then_some(page.chat_page);
    }
}
