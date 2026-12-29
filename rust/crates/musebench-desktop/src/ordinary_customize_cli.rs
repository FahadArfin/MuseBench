use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use gpui_kit::component::{input::{Textarea, TextareaState}};
use gpui_kit::{assets::IconName, component::Icon};
use musebench_platform::ordinary_profile::{PreparedSkill, SkillDraftSource};
include!("ordinary_customize_skill_actions.rs");
include!("ordinary_customize_skill_form.rs");
impl OrdinaryStartupView {
    fn read_custom_skills(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.skill_owner_active() || self.customize.skills_editor.request.is_some()
            || self.customize.skills_editor.draft.is_some() && !self.customize.skills_editor.unknown {
            return;
        }
        let Some((target, _)) = &self.customize.owner else {
            return;
        };
        if &self.selected!=target {
            return;
        }
        let Some(attempt) = self.customize.attempt.checked_add(1) else {
            return;
        };
        let selection = format!("{}-customize-{attempt}", self.saved.generation);
        let Ok(mut picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.customize.notice = "Muse CLI selection could not be opened.".into();
            cx.notify();
            return;
        };
        let target = target.clone();
        self.customize.attempt = attempt;
        self.customize.pending = true;
        self.customize.skills = None;
        self.customize.notice =
            "Choose the Muse CLI executable to read its skill inventory.".into();
        self.customize.skill_offset = 0;
        cx.spawn_in(w,async move|this,cx|{
            let image=loop{
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(response)=this.update_in(cx,|this,w,cx|{
                    let current=this.customize.attempt==attempt&&this.customize.pending&&!this.closing&&this.section==Section::Appearance&&this.customize.shown&&this.selected==target&&this.saved.sidebar.active==target;
                    let response=picker.poll(current,w,cx);
                    if this.customize.attempt==attempt && this.customize.pending && (matches!(response,FilePoll::Cancelled|FilePoll::Failed)||!current){this.customize.pending=false;this.customize.notice=if current && matches!(response,FilePoll::Failed){picker.failure_notice()}else{"Skill inventory inspection closed."}.into();cx.notify();}
                    if current{response}else{FilePoll::Cancelled}
                })else{return;};
                match response{FilePoll::Waiting|FilePoll::Verifying=>continue,FilePoll::Ready(im)=>break im,_=>return}
            };
            let Ok(Some((_,owner)))=this.update(cx,|this,cx|{
                let state=&mut this.customize;
                if state.attempt != attempt || !state.pending { return None; }
                let owner=state.owner.take();if owner.is_none(){state.pending=false;state.notice="Inspect the current project again.".into();cx.notify();}
                owner
            })else{return;};
            let job=cx.background_executor().spawn(async move{
                let rows=owner.skills(&image,&selection,Instant::now()+Duration::from_secs(25));
                (owner,rows)
            });
            let (owner,rows)=job.await;
            let _=this.update(cx,|this,cx|{
                let _grant=picker;
                if this.customize.attempt != attempt || !this.customize.pending { return; }
                this.customize.pending=false;
                if this.selected==target && this.saved.sidebar.active==target && this.customize.attempt==attempt
                    && this.customize.shown_tab()==Some("skills") {
                    this.customize.owner=Some((target,owner));
                    match rows{
                        Ok(rows)=>{
                            let editor = &mut this.customize.skills_editor;
                            this.customize.notice=if editor.unknown {
                                "Read the current inventory. Check whether the earlier change was applied. No command was repeated."
                            } else {
                                "Read the selected Muse CLI’s skill inventory."
                            }.into();
                            editor.unknown=false;
                            this.customize.skills=Some(rows);
                        },
                        Err(_)=>{this.customize.notice="The CLI inventory could not be verified. The editor has kept your draft.".into();}
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn customize_skill_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let reviewing = self.customize.skills_editor.request.is_some() || self.customize.skills_editor.draft.is_some();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Button::new("settings.customize.skills.inspect")
                    .rounded_full().label("Check installed skills with Muse CLI")
                    .on_activate(
                        busy || self.customize.skills_editor.request.is_some()
                            || reviewing && !self.customize.skills_editor.unknown,
                        cx.listener(|this, _, w, cx| this.read_custom_skills(w, cx)),
                    ),
            )
            ;
        if cfg!(feature = "standalone") {
            panel = div().flex().flex_col().gap_3().child(self.skill_setup_controls(busy, cx)).child(div().flex().child(panel));
        }
        let Some(result) = &self.customize.skills else {
            return panel;
        };
        let needle = self.customize.installed_query.read(cx).value().trim().to_lowercase();
        let mut matched = result.rows.iter().enumerate().filter(|(_, row)| {
            installed_match(&needle, &[&row.title, &row.description, &row.scope, &row.name,
                &row.id, row.activation, if row.diagnostics > 0 { "diagnostics" } else { "" }])
        }).collect::<Vec<_>>();
        // Keep original indexes for activation changes while arranging the
        // inventory by source. The CLI may also report an unknown scope.
        matched.sort_by(|(_, a), (_, b)| a.scope.cmp(&b.scope).then_with(|| a.title.cmp(&b.title)));
        let count = matched.len();
        let at = self.customize.skill_offset.min(count.saturating_sub(1) / 15 * 15);
        if result.rows.is_empty() {
            panel = panel.child("The CLI returned no skills.");
        } else {
            panel = panel.child(div().id("settings.customize.skills.inventory").role(Role::Heading)
                .pt_2().text_lg().font_weight(FontWeight::SEMIBOLD).child("Installed skills"))
                .child(Input::new(&self.customize.installed_query)
                .aria_label("Search installed skills").disabled(busy || reviewing))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child("Search by name, description, source or activation. Search diagnostics to find issues."));
            if count == 0 {
                panel = panel.child("No installed skills match this search.");
            } else {
                panel = panel.child(format!("Installed skills {}–{} of {count} matches · {} total",
                    at + 1, (at + 15).min(count), result.rows.len()));
            }
        }
        let mut group: Option<&str> = None;
        for (index, row) in matched.into_iter().skip(at).take(15) {
            if group != Some(row.scope.as_str()) {
                group = Some(row.scope.as_str());
                let label = if row.scope.is_empty() { "Other sources".to_owned() }
                    else { format!("{} skills", row.scope) };
                panel = panel.child(div().id(SharedString::from(format!("settings.customize.skills.group.{index}")))
                    .role(Role::Heading).pt_2().text_sm().font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground).child(label));
            }
            let mut summary = div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD)
                    .child(if row.title.is_empty() { row.id.clone() } else { row.title.clone() }))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(format!("{} · {}", row.id, row.activation)));
            if !row.description.is_empty() {
                summary = summary.child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(row.description.clone()));
            }
            let mut card = div().flex().flex_col().min_w_0().gap_2().p_3().rounded_lg()
                .border_1().border_color(cx.theme().border)
                .child(div().flex().items_start().gap_3()
                    .child(div().size(px(36.)).flex_none().rounded_lg().bg(cx.theme().muted)
                        .flex().items_center().justify_center()
                        .child(Icon::new(IconName::BookOpen).size(px(20.))
                            .text_color(cx.theme().muted_foreground)))
                    .child(summary));
            if let Some(tokens) = row.startup_tokens {
                card = card.child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(format!("Estimated startup tokens · {tokens}")));
            }
            if row.diagnostics>0{card=card.child(format!("Skill diagnostics · {}",row.diagnostics));}
            if let Some(tokens) = row.invocation_tokens {
                card = card.child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(format!("Estimated invocation tokens · {tokens}")));
            }
            if cfg!(feature = "standalone") && row.can_change_activation() {
                card = card.child(self.skill_activation_controls(index, &row.id, row.activation,
                    busy || reviewing || self.customize.skills_editor.unknown, cx));
            } else if let Some(reason) = row.unavailable_reason { card = card.child(reason); }
            panel = panel.child(card);
        }
        if result.diagnostics>0{panel=panel.child(format!("Catalog diagnostics · {}",result.diagnostics));}
        if result.omitted > 0 {
            panel = panel.child(format!("{} omitted CLI records", result.omitted));
        }
        if count > 15 {
            panel = panel
                .child(
                    Button::new("settings.customize.skills.prev")
                        .label("Previous installed skills")
                        .on_activate(
                            busy || reviewing || at == 0,
                            cx.listener(move |this, _, _, cx| {
                                this.customize.skill_offset = at.saturating_sub(15);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("settings.customize.skills.next")
                        .label("More installed skills")
                        .on_activate(
                            busy || reviewing || at + 15 >= count,
                            cx.listener(move |this, _, _, cx| {
                                this.customize.skill_offset = at + 15;
                                cx.notify();
                            }),
                        ),
                );
        }
        panel
    }
}
