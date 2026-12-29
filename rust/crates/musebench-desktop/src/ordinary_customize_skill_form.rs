impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn open_reply_skill(
        &mut self, text: String, owner: SavedCustomize, w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.open_sourced_skill(text, None, owner, w, cx);
    }

    pub(in crate::ordinary_startup_view) fn open_sourced_skill(
        &mut self, text: String, lesson_title: Option<String>, owner: SavedCustomize,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || self.customize.skill_private() || self.customize.skills_editor.unknown
            || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
        {
            self.status = "Couldn’t open a new skill draft. Finish any existing edits first.".into();
            return;
        }
        if !self.select_customize_tab("skills", w, cx) { return; }
        self.customize.owner = Some((self.selected.clone(), owner));
        self.start_skill_form(Some((text, lesson_title)), w, cx);
    }

    fn start_skill_form(&mut self, seed: Option<(String, Option<String>)>, w: &mut Window, cx: &mut Context<Self>) {
        if self.customize.skill_private() || self.customize.skills_editor.unknown { return; }
        let name = cx.new(|cx| InputState::new(w,cx).placeholder("lowercase-skill-name")
            .validate(|s,_| s.len() <= 64 && s.bytes().all(|c|c.is_ascii_lowercase() || c.is_ascii_digit() || c==b'-')));
        let description = cx.new(|cx| InputState::new(w,cx).placeholder("When should Muse use this skill?")
            .validate(|s,_|s.encode_utf16().count() <= 500 && !s.chars().any(char::is_control)));
        let origin_warning = match &seed {
            Some((_, Some(title))) => {
                description.update(cx, |field, cx| field.set_value(title.clone(), w, cx));
                Some("Review this project lesson before installing it as a user skill. A passed check does not verify its instructions. Remove secrets and project-specific details. Revoking the lesson will not uninstall the skill.")
            }
            Some(_) => Some("This draft contains untrusted assistant output. Review every instruction and remove secrets, private details and unsafe commands before saving or installing."),
            None => None,
        };
        let instructions = cx.new(|cx| {
            let mut field = TextareaState::new(w,cx).placeholder("Instructions for Muse");
            if let Some((text, _)) = seed { field.set_value(text, w, cx); }
            field
        });
        name.read(cx).focus_handle(cx).focus(w,cx);
        self.customize.skills_editor.draft = Some(SkillForm { name, description, instructions, origin_warning });
        self.customize.notice.clear();
        cx.notify();
    }

    fn skill_activation_controls(&self, index: usize, id: &str, previous: &'static str,
        disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut actions = div().flex().flex_wrap().gap_2();
        let attempt = self.customize.attempt;
        for (next, label) in [("on", "Enable"), ("user-only", "Only when invoked"), ("off", "Disable")] {
            if next == previous { continue; }
            let id = id.to_owned();
            let query = self.customize.installed_query.read(cx).value().to_string();
            let page = self.customize.skill_offset;
            actions = actions.child(Button::new(SharedString::from(format!("settings.customize.skill.{index}.{next}")))
                .label(format!("{label} · {id}"))
                .on_activate(disabled, cx.listener(move |v, _, _, cx| {
                    if !v.skill_owner_active() || v.busy() || v.customize.attempt != attempt
                        || v.customize.skill_offset != page
                        || v.customize.installed_query.read(cx).value().as_ref() != query.as_str()
                        || v.customize.skills_editor.request.is_some() || v.customize.skills_editor.draft.is_some()
                        || v.customize.skills_editor.unknown { return; }
                    let Some(row) = v.customize.skills.as_ref().and_then(|c| c.rows.get(index)) else { return };
                    if row.id != id || row.activation != previous || !row.can_change_activation() { return; }
                    let change = SkillChange::Activation {id:id.clone(), scope:row.scope.clone(), previous, next};
                    v.customize.skills_editor.request = Some(ReviewSkill::new(change));
                    v.customize.notice = "Review the skill activation change above the inventory.".into();
                    cx.notify();
                })));
        }
        actions
    }

    fn skill_setup_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize.skills_editor;
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        if let Some(warning) = state.draft.as_ref().and_then(|draft| draft.origin_warning) {
            panel = panel.child(warning);
        }
        if let Some(review) = &state.request {
            let stamp = review.stamp.clone();
            let cancel = stamp.clone();
            let (label, back) = match &review.change {
                SkillChange::Install(skill) => {
                    panel = panel.child(format!("Review {} · user scope", skill.name()))
                        .child("Muse CLI will validate the reviewed folder, install it for this profile and read the inventory again. Muse may select installed skills automatically in future runs. Review all instructions and keep secrets out of skill files.")
                        .child(format!("SKILL.md · SHA-256 {}",skill.sha256()))
                        .child(div().id("settings.customize.skill.preview").role(Role::Group)
                            .aria_label("Skill file for review").p_2().border_1().border_color(cx.theme().border)
                            .max_h(px(300.)).overflow_scroll().child(skill.text().to_owned()));
                    if let Some(files) = skill.imported_files() {
                        let bytes = files.iter().map(|(_, size)| *size).sum::<u64>();
                        let mut list = div().id("settings.customize.skill.members").role(Role::Group)
                            .aria_label("Files included in this installation").flex().flex_col().gap_1()
                            .min_w_0().max_h(px(190.)).overflow_y_scroll();
                        for (index, (name, size)) in files.iter().enumerate() {
                            let mut row = div().flex_none().flex().flex_wrap().gap_1().min_w_0()
                                .child(format!("{} · {size} bytes", super::instructions::disclose(name)));
                            if skill.support_text(index).is_some() {
                                let source = stamp.clone();
                                let opened = review.support == Some(index);
                                row = row.child(Button::new(("settings.customize.skill.open", index))
                                    .label(if opened { "Hide text" } else { "Review text" })
                                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                                        if v.busy() || !v.skill_owner_active() || !w.is_visible()
                                            || !w.is_window_active() || shortcuts::native_composition() { return; }
                                        let Some(request) = &mut v.customize.skills_editor.request else { return };
                                        if !Arc::ptr_eq(&request.stamp, &source) { return; }
                                        request.support = (!opened).then_some(index);
                                        request.stamp = Arc::new(());
                                        cx.notify();
                                    })));
                            } else if name != "SKILL.md" {
                                row = row.child("Review in source folder");
                            }
                            list = list.child(row);
                        }
                        let action = stamp.clone();
                        let acknowledged = review.files_reviewed;
                        let folder = super::instructions::disclose(skill.selected_folder_name().unwrap_or_default());
                        panel = panel.child(format!("Selected folder · {folder} · {} files · {bytes} bytes", files.len()))
                            .child(format!("Folder SHA-256 · {}", skill.tree_hash()))
                            .child(list);
                        if let Some((index, name, text)) = review.support.and_then(|index| {
                            Some((index, &files.get(index)?.0, skill.support_text(index)?))
                        }) {
                            panel = panel.child(format!("Untrusted text · {}", super::instructions::disclose(name)))
                                .child("Line endings, tabs and invisible formatting appear in ⟦brackets⟧. No code runs in this preview.")
                                .child(div().id(("settings.customize.skill.support", index)).role(Role::Group)
                                    .aria_label("Supporting file text").p_2().border_1().border_color(cx.theme().border)
                                    .font_family("Consolas").min_w_0().max_h(px(240.)).overflow_scroll()
                                    .child(if text.is_empty() { "⟦Empty file⟧".to_owned() }
                                        else { super::instructions::disclose(text) }));
                        }
                        panel = panel
                            .child("Previews show complete UTF-8 files up to 16 KiB and 512 line breaks each, with a 1 MiB total limit. Binary or potentially sensitive files may be withheld. Check all other files in the source folder, especially scripts. Installation includes the full folder and records its source path locally. Changes require a new review.")
                            .child(Button::new("settings.customize.skill.acknowledge")
                                .label(if acknowledged { "Files reviewed · Undo" } else { "I reviewed the instructions and files" })
                                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                                    if v.busy() || !v.skill_owner_active() || !w.is_visible() || !w.is_window_active() { return; }
                                    let Some(current) = &mut v.customize.skills_editor.request else { return };
                                    if !Arc::ptr_eq(&current.stamp, &action) || current.files_reviewed != acknowledged { return; }
                                    current.files_reviewed = !acknowledged;
                                    current.stamp = Arc::new(());
                                    cx.notify();
                                })));
                    }
                    ("Choose Muse CLI and install this skill", if state.draft.is_some() {"Edit skill"} else {"Cancel"})
                }
                SkillChange::Activation { id, scope, previous, next } => {
                    panel = panel.child(format!("Change {id} · {scope} · {previous} → {next}"))
                        .child(match *next {
                            "user-only" => "Allow this skill only when you explicitly invoke it.",
                            "on" => "Allow Muse to select this skill automatically in future sessions.",
                            _ => "Disable this skill for future sessions.",
                        });
                    ("Choose Muse CLI and change activation", "Keep current activation")
                }
            };
            return panel.child(div().flex().flex_wrap().gap_2()
                .child(Button::new("settings.customize.skill.apply").label(label)
                    .on_activate(busy || !review.ready(), cx.listener(move |v, _, w, cx| v.confirm_skill(&stamp, w, cx))))
                .child(Button::new("settings.customize.skill.cancel").label(back)
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if !v.customize.pending && v.customize.skills_editor.request.as_ref().is_some_and(|r|Arc::ptr_eq(&r.stamp,&cancel)) {
                            v.customize.skills_editor.request = None;
                            v.customize.notice.clear();
                            cx.notify();
                        }
                    }))));
        }
        if let Some(draft) = &state.draft {
            let name = draft.name.clone();
            if state.unknown {
                panel = panel.child("Choose Muse CLI above to check whether the change was saved. Your draft stays here.");
            }
            return panel.child("Create a skill for this profile")
                .child(Input::new(&draft.name).aria_label("Skill name").disabled(busy))
                .child(Input::new(&draft.description).aria_label("Skill description").disabled(busy))
                .child(Textarea::new(&draft.instructions).aria_label("Skill instructions").disabled(busy))
                .child("Review creates a local draft file. It stays in this profile even if you cancel installation.")
                .child(div().flex().flex_wrap().gap_2()
                    .child(Button::new("settings.customize.skill.prepare").label("Prepare skill for review")
                        .on_activate(busy || state.unknown, cx.listener(|v, _, _, cx| v.review_new_skill(None, cx))))
                    .child(Button::new("settings.customize.skill.discard").label("Discard editor changes")
                        .on_activate(busy, cx.listener(move |v, _, _, cx| {
                            if !v.customize.pending && v.customize.skills_editor.draft.as_ref().is_some_and(|d|d.name==name) {
                                v.customize.skills_editor.draft = None;
                                if !v.customize.skills_editor.unknown {v.customize.notice.clear();}
                                cx.notify();
                            }
                        }))));
        }
        if state.unknown {
            return panel.child("Read the current skill inventory to resolve the last change.");
        }
        panel = panel.child(div().flex().flex_wrap().gap_2().child(Button::new("settings.customize.skill.import").primary().rounded_full().icon(ShellIcon::Plus).label("Add skill folder")
            .on_activate(busy, cx.listener(|v, _, w, cx| v.choose_skill_folder(w, cx))))
            .child(Button::new("settings.customize.skill.new").rounded_full().label("Create skill")
            .on_activate(busy, cx.listener(|v, _, w, cx| {
                if !v.busy() && v.skill_owner_active() {
                    v.start_skill_form(None, w, cx);
                }
            }))))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Choose a folder containing SKILL.md. Review files before installing."))
            .child(div().pt_2().font_weight(FontWeight::SEMIBOLD).child("Included with MuseBench"));
        let mut pack = div().flex().flex_wrap().gap_2();
        for (id,title) in [("musebench-ui-parity","UI parity review"),("musebench-runtime-check","Fix a runtime check"),
            ("musebench-release-check","Release verification")] {
            pack = pack.child(Button::new(SharedString::from(format!("settings.customize.pack.{id}")))
                .rounded_full().label(title).on_activate(busy, cx.listener(move |v, _, _, cx| v.review_new_skill(Some(id), cx))));
        }
        panel.child(pack)
    }
}
