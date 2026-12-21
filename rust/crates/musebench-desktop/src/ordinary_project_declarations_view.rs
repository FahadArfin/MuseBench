use super::*;
use crate::ordinary_code_actor::{DeclarationPage, DeclarationRead, DeclarationTicket};
#[derive(Default)]
pub(super) struct DeclarationsUi {
    discovery_ticket: Option<OrdinaryTicket>,
    discovery_binding: Option<(DeclarationRead, u64)>,
    discovery_rows: Vec<String>,
    discovery_status: String,
    ticket: Option<DeclarationTicket>,
    binding: Option<(DeclarationRead, u64)>,
    page: Option<DeclarationPage>,
    message: String,
}
impl DeclarationsUi {
    pub(super) fn busy(&self) -> bool {
        self.ticket.is_some() || self.discovery_ticket.is_some()
    }
}
impl OrdinaryCodeView {
    fn declaration_binding(&self) -> Option<DeclarationRead> {
        if self.stale || self.closing || self.actor_stopped {
            return None;
        }
        let s = self.snapshot.as_ref()?;
        Some(DeclarationRead {
            project_id: s.active.as_ref()?.project_id.clone(),
            selection: s.selection.clone(),
            revision: s.revision,
        })
    }
    fn read_project_declarations(&mut self) {
        if self.pending.is_some() || self.declarations.busy() {
            return;
        }
        let Some(binding) = self.declaration_binding() else {
            return;
        };
        self.declarations.page = None;
        match self.actor.read_project_declarations(binding.clone()) {
            Ok(ticket) => {
                self.declarations.ticket = Some(ticket);
                self.declarations.binding = Some((binding, self.event_epoch));
                self.declarations.message = "Reading declarations in the selected project…".into();
            }
            Err(_) => self.declarations.message = "Project declarations are unavailable.".into(),
        }
    }
    fn inspect_profile_catalog(&mut self) {
        if self.pending.is_some() || self.declarations.busy() {
            return;
        }
        let Some(binding) = self.declaration_binding() else { return };
        let Some(task_id) = self.snapshot.as_ref().and_then(|snapshot| snapshot.active.as_ref())
            .and_then(|owner| owner.task_id.clone()) else { return };
        self.declarations.discovery_binding = Some((binding, self.event_epoch));
        self.declarations.discovery_rows.clear();
        let operation = OrdinaryCodeOperation::CodeDiscoveryInspect(OrdinaryCodeDiscoveryInspectParams { task_id });
        match self.actor.submit(operation) {
            Ok(ticket) => {
                self.declarations.discovery_ticket = Some(ticket);
                self.declarations.discovery_status = "Reading the profile catalog…".into();
            }
            Err(_) => self.declarations.discovery_status = "Profile catalog unavailable.".into(),
        }
    }

    fn discovery_current(&self) -> bool {
        self.declarations.discovery_binding.as_ref().is_some_and(|(binding, epoch)| {
            *epoch == self.event_epoch && self.declaration_binding().as_ref() == Some(binding)
        })
    }

    fn poll_profile_catalog(&mut self) -> bool {
        let Some(reply) = self.declarations.discovery_ticket.as_ref().and_then(|ticket| ticket.poll()) else { return false };
        self.declarations.discovery_ticket = None;
        self.declarations.discovery_rows.clear();
        if !self.discovery_current() {
            self.declarations.discovery_status.clear();
            return true;
        }
        let page = reply.ok().and_then(|response| response.result);
        if let Some(OrdinaryCodeResult::CodeDiscoveryInspect(OrdinaryCodeData::Inline(page))) = page {
            if let OrdinaryCodeData::Inline(rows) = page.rows {
                let total = rows.len();
                for row in rows {
                    self.declarations.discovery_rows.push(format!("{} · {} · {}", row.name,
                        row.transport.as_deref().unwrap_or(if row.id.starts_with("plugin:") { "Installed plugin" } else { "Unknown transport" }), row.reason.as_deref().unwrap_or("Unavailable")));
                }
                self.declarations.discovery_status = format!("{total} profile sources.");
                return true;
            }
        }
        self.declarations.discovery_status = "Catalog unavailable. The inputs changed or require access to plugin packages, executable settings, or sign-in.".into();
        true
    }

    pub(super) fn poll_project_declarations(&mut self) -> bool {
        let discovery_changed = self.poll_profile_catalog();
        let Some(result) = self.declarations.ticket.as_ref().and_then(|t| t.poll()) else {
            return discovery_changed;
        };
        self.declarations.ticket = None;
        if !self
            .declarations
            .binding
            .as_ref()
            .is_some_and(|(binding, epoch)| {
                Some(binding.clone()) == self.declaration_binding() && *epoch == self.event_epoch
            })
        {
            self.declarations.page = None;
            self.declarations.message = "The selected project changed. Inspect again.".into();
            return true;
        }
        match result {
            Ok(Some(page)) => {
                self.declarations.page = Some(page);
                self.declarations.message.clear();
            }
            _ => {
                self.declarations.page = None;
                self.declarations.message = "Project declarations could not be confirmed.".into();
            }
        }
        true
    }
    pub(super) fn project_declaration_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel=panel.child(div().id("ordinary.project.declarations.heading").role(Role::Heading).child("Project MCP declarations"))
   .child("Direct MCP declarations in the selected project.")
   .child(Button::new("ordinary.project.declarations.read").label("Inspect project declarations").disabled(busy||self.declarations.busy()||self.declaration_binding().is_none()).on_click(cx.listener(|this,_,_,cx|{this.read_project_declarations();cx.notify();})));
        if !self.declarations.message.is_empty() {
            panel = panel.child(self.declarations.message.clone());
        }
        if let Some(page) = &self.declarations.page {
            if self.declarations.binding.as_ref().is_some_and(|(b, e)| {
                Some(b.clone()) == self.declaration_binding() && *e == self.event_epoch
            }) {
                if page.rows.is_empty() {
                    panel = panel.child("No displayable project-local declarations found.");
                }
                for (i, row) in page.rows.iter().enumerate() {
                    let text = format!(
                        "{} · {} · {} · not available to on-demand discovery",
                        row.origin, row.name, row.transport
                    );
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!(
                                "ordinary.project.declaration.{i}"
                            )))
                            .role(Role::Group)
                            .aria_label(text.clone())
                            .child(text),
                    );
                }
                if page.withheld > 0 {
                    panel = panel.child(format!(
                        "{} additional declarations are not shown.",
                        page.withheld
                    ));
                }
            }
        }
        if self.available(OrdinaryCodeMethod::CodeDiscoveryInspect) {
            let has_task = self.snapshot.as_ref().and_then(|s| s.active.as_ref()).and_then(|target| target.task_id.as_ref()).is_some();
            panel = panel.child(div().id("ordinary.discovery.heading").role(Role::Heading).child("Profile discovery catalog"))
                .child("Inspect configured sources for this profile and the selected project. The catalog includes declarations from installed plugins. Reviewed execution settings and sign-in require additional access.")
                .child(Button::new("ordinary.discovery.inspect").label("Inspect profile sources")
                    .on_activate(busy || self.declarations.busy() || self.declaration_binding().is_none() || !has_task, cx.listener(|this, _, _, cx| {
                        this.inspect_profile_catalog();
                        cx.notify();
                    })));
            if self.discovery_current() {
                panel = panel.child(div().id("ordinary.discovery.status").role(Role::Status).child(self.declarations.discovery_status.clone()));
                for (i,row) in self.declarations.discovery_rows.iter().enumerate() {
                    panel = panel.child(div().id(SharedString::from(format!("ordinary.discovery.row.{i}"))).role(Role::Group).aria_label(row.clone()).child(row.clone()));
                }
            }
        }
        panel
    }
}
