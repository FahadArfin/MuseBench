//! Changes are tied to the open source. Search only opens saved files from
//! the verified result list.
use super::*;
#[path="ordinary_sites_reference_view.rs"]
mod references;
use crate::ordinary_code_actor::LocalSitesActor;

pub(super) struct PageFields {
    title: Entity<InputState>,
    body: Entity<TextareaState>,
}

impl PageFields {
    pub(super) fn new(w: &mut Window, cx: &mut App) -> Self {
        Self {
            title: cx.new(|cx| InputState::new(w,cx).placeholder("Page title")),
            body: cx.new(|cx| TextareaState::new(w,cx).auto_grow(3,7).placeholder("Introduction (optional)")),
        }
    }

    pub(super) fn composing(&self, w: &mut Window, cx: &mut App) -> bool {
        self.title.update(cx,|v,cx| v.marked_text_range(w,cx).is_some())
            || self.body.update(cx,|v,cx| v.marked_text_range(w,cx).is_some())
    }

    pub(super) fn clear(&self, w: &mut Window, cx: &mut App) {
        self.title.update(cx,|v,cx| v.set_value("",w,cx));
        self.body.update(cx,|v,cx| v.set_value("",w,cx));
    }

    fn generated(&self, destination: &str, styled: bool, cx: &App) -> Option<String> {
        LocalSitesActor::page_source(
            destination, self.title.read(cx).value().as_ref(), self.body.read(cx).value().as_ref(), styled,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Search,
    Add,
    Page,
    Inter,
    Copy,
    Rename,
    MoveAssets,
    MoveFolder,
    Remove,
    Discard,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Add => "add",
            Self::Page => "page",
            Self::Inter => "inter",
            Self::Copy => "copy",
            Self::Rename => "rename",
            Self::MoveAssets => "moveAssets",
            Self::MoveFolder => "moveFolder",
            Self::Remove => "remove",
            Self::Discard => "discard",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Search => "Find in site",
            Self::Add => "New source file",
            Self::Page => "New webpage",
            Self::Inter => "Add bundled Inter fonts…",
            Self::Copy => "Duplicate file",
            Self::Rename => "Rename or move file",
            Self::MoveAssets => "Move images and fonts in folder",
            Self::MoveFolder => "Move entire folder",
            Self::Remove => "Remove file",
            Self::Discard => "Discard edits to this file",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Asset {
    editor: String,
    page_id: String,
    bytes: usize,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Form {
    owner: SourceOwner,
    file: String,
    action: Action,
    asset: Option<Asset>,
    review: Option<references::Review>,
}

impl Form {
    pub(super) fn manages_asset(&self) -> bool { self.asset.is_some() }

    pub(super) fn moving_folder(&self) -> bool { matches!(self.action, Action::MoveAssets | Action::MoveFolder) }

    fn editor(&self) -> &str {
        self.asset.as_ref().map_or(&self.file, |asset| &asset.editor)
    }

    fn bind_asset(&self, request: &mut Value) {
        if let Some(asset) = &self.asset {
            request["asset"] = json!({"editor":asset.editor,"pageId":asset.page_id,"bytes":asset.bytes});
        }
    }

    fn valid_destination(&self, destination: &str) -> bool {
        if self.action == Action::Inter {
            self.asset.is_none() && destination == LocalSitesActor::INTER_PATH
        } else if self.action == Action::MoveFolder {
            self.asset.is_none() && LocalSitesActor::source_folder_target(
                &self.file, destination, &self.file,
            ).is_some()
        } else if self.action == Action::MoveAssets {
            self.asset.is_some() && LocalSitesActor::asset_folder_target(
                &self.file, destination, &self.file,
            ).is_some()
        } else if self.asset.is_some() {
            LocalSitesActor::asset_destination(&self.file, destination)
        } else {
            valid_source_path(destination) && destination != self.file
        }
    }

    // The complete binary catalog and this page of text files are already
    // available. The native review also checks every off-page source file.
    fn folder_issue(&self, site: &SitesUi, destination: &str) -> Option<String> {
        if !self.moving_folder() { return None; }
        let (old, _) = self.file.rsplit_once('/')?;
        let page = site.source_page.as_ref()?;
        for entry in page.assets.iter().chain(page.files.iter()) {
            if LocalSitesActor::source_folder_conflicts(destination, &entry.path) {
                return Some(format!("Choose an unused folder. This destination conflicts with {}.",
                    visible_source_path(&entry.path)));
            }
        }
        for asset in page.assets.iter().chain(page.files.iter()) {
            if (self.action == Action::MoveFolder || page.assets.iter().any(|row| row.path == asset.path))
                && asset.path.strip_prefix(old).is_some_and(|tail| tail.starts_with('/'))
                && (if self.action == Action::MoveFolder {
                    LocalSitesActor::source_folder_target(&self.file, destination, &asset.path)
                } else { LocalSitesActor::asset_folder_target(&self.file, destination, &asset.path) }).is_none()
            {
                return Some(format!("Choose a shorter folder. The resulting path for {} exceeds the site's limits.",
                    visible_source_path(&asset.path)));
            }
        }
        None
    }

    fn needs_review(&self) -> bool {
        if self.moving_folder() {
            return self.review.as_ref().is_none_or(|review| !review.moves_seen());
        }
        self.asset.is_some() && self.review.is_none() && matches!(self.action, Action::Rename | Action::Remove)
    }

    fn clean_editor(&self, site: &SitesUi, cx: &App) -> bool {
        site.selected_unsaved(cx) == 0
            && !site.buffers.stale() && !site.buffers.conflict()
    }

    fn ready(&self, site: &SitesUi, cx: &App) -> bool {
        site.local_editor
            && site.source_owner().as_ref() == Some(&self.owner)
            && site.file.as_deref() == Some(self.editor())
            && self.asset.as_ref().is_none_or(|asset| {
                site.buffers.saved_source().is_some()
                    && site.source_page_current(&self.owner, &asset.page_id)
                    && site.source_page.as_ref().is_some_and(|page| page.visible_asset(&self.file, asset.bytes))
            })
            && !site.other_edits(cx)
            && !site.unknown
            && !site.busy()
            && match self.action {
                Action::Search => !site.buffers.stale(),
                Action::Discard => site.source_edited(cx),
                _ => self.clean_editor(site,cx),
            }
    }

    fn open<T: SitesScreen>(&self, this: &mut T, w: &mut Window, cx: &mut Context<T>) {
        if this.site_actions_blocked() || this.preview_active() || this.site_state().composing(w,cx) { return; }
        let site = this.site_state_mut();
        if site.source_form.is_some() || !self.ready(site,cx) { return; }
        site.source_path.update(cx,|field,cx| {
            let value = match self.action {
                Action::Rename => self.file.as_str(),
                Action::Inter => LocalSitesActor::INTER_PATH,
                Action::MoveAssets | Action::MoveFolder => self.file.rsplit_once('/').map_or("", |(folder, _)| folder),
                Action::Search => self.file.rsplit('/').next().unwrap_or(""),
                _ => "",
            };
            field.set_value(value.to_owned(),w,cx);
            if !matches!(self.action,Action::Remove|Action::Discard|Action::Inter) { field.focus(w,cx); }
        });
        site.source_form = Some(self.clone());
        if let Some(comparison) = &mut site.comparison { comparison.cancel_restore(); }
        site.confirm_replace = None;
        site.message.clear();
        cx.notify();
    }

    pub(super) fn discarding(&self, site: &SitesUi, cx: &App) -> bool {
        self.action == Action::Discard && self.ready(site,cx)
    }

    pub(super) fn accepts(&self, site: &SitesUi, destination: &str, result: &Open, cx: &App) -> bool {
        let moved = if self.action == Action::MoveFolder {
            LocalSitesActor::source_folder_target(&self.file, destination, &self.file)
        } else { None };
        let next = if self.asset.is_some() { self.editor() }
            else if self.action == Action::MoveFolder { moved.as_deref().unwrap_or("") }
            else if self.action == Action::Remove { "index.html" } else { destination };
        !self.needs_review() && site.source_form.as_ref() == Some(self)
            && self.ready(site, cx)
            && site.source_path.read(cx).value().as_ref() == destination
            && result.file.as_deref() == Some(next)
            && result.item.id == self.owner.id
            && result.item.draft_hash != self.owner.draft_hash
            && result.revision != self.owner.revision
            && match self.action {
                Action::Add => result.text.as_deref() == Some(""),
                Action::Inter => destination == LocalSitesActor::INTER_PATH
                    && result.text.as_deref() == Some(LocalSitesActor::inter_css()),
                Action::Page => result.has_styles == site.has_styles
                    && site.page_fields.generated(destination,site.has_styles,cx)
                        .is_some_and(|expected| result.text.as_deref() == Some(expected.as_str())),
                Action::Copy => result.text.as_deref() == site.buffers.saved_source(),
                Action::Rename | Action::MoveAssets | Action::MoveFolder => site.buffers.saved_source().zip(result.text.as_deref())
                    .is_some_and(|(original,delivered)| self.review.as_ref().map_or_else(
                        || delivered == original, |review| review.accepts_rename(self.editor(),original,delivered))),
                Action::Remove => self.asset.is_none() || result.text.as_deref() == site.buffers.saved_source(),
                Action::Discard | Action::Search => false,
            }
    }

    pub(super) fn completed(&self) -> &'static str {
        match self.action {
            Action::Add => "Created an empty local source file. Enter its contents below.",
            Action::Inter => "Added bundled Inter fonts and opened their stylesheet. Link it from your page and apply the font in your CSS.",
            Action::Page => "Page created. Select it under Site pages in the preview. Add a link from the homepage when ready.",
            Action::Copy if self.asset.is_some() => "Asset duplicated. Browse saved files to see both copies.",
            Action::MoveFolder if self.review.as_ref().is_some_and(|v|v.has_repairs()) =>
                "Folder moved and selected links updated. Check remaining links manually. The previous draft is in saved versions.",
            Action::MoveFolder => "Folder moved. Links were left unchanged; check them manually. The previous draft is in saved versions.",
            Action::MoveAssets if self.review.as_ref().is_some_and(|v|v.has_repairs()) =>
                "Images and fonts moved. Selected links were updated. The previous draft is in saved versions.",
            Action::MoveAssets => "Images and fonts moved. Links were left unchanged. The previous draft is in saved versions.",
            Action::Remove if self.asset.is_some() => "Asset removed. You can recover it from saved versions.",
            Action::Rename if self.asset.is_some() && self.review.as_ref().is_some_and(|v|v.has_repairs()) =>
                "Asset renamed and selected links updated. Check other references manually. The previous draft is in saved versions.",
            Action::Rename if self.asset.is_some() => "Asset renamed. Links were left unchanged. The previous draft is in saved versions.",
            Action::Copy => "Opened a separate copy. The original file is unchanged.",
            Action::Search => "Search complete.",
            Action::Rename if self.review.as_ref().is_some_and(|v| v.has_repairs()) =>
                "File renamed and selected links repaired. The previous draft is in saved versions.",
            Action::Rename => "File renamed. Check links to this file and relative paths inside it. The previous draft is in saved versions.",
            Action::Remove => "File removed from the draft. You can recover it from saved versions.",
            Action::Discard => "File reloaded. Other unsaved files were kept.",
        }
    }
}

pub(super) fn buttons<T: SitesScreen>(this: &T, disabled: bool, cx: &mut Context<T>) -> Div {
    let site = this.site_state();
    let mut row = div().flex().flex_wrap().gap_1();
    let (Some(owner), Some(file)) = (site.source_owner(), &site.file) else { return row; };
    for action in [Action::Search, Action::Page, Action::Add, Action::Inter, Action::Copy, Action::Rename, Action::MoveFolder, Action::Remove, Action::Discard] {
        if file == "index.html" && matches!(action, Action::Rename | Action::Remove) { continue; }
        if action == Action::MoveFolder && !file.contains('/') { continue; }
        if action == Action::Discard && !site.source_edited(cx) { continue; }
        let form = Form { owner: owner.clone(), file: file.clone(), action, asset: None, review:None };
        let id = SharedString::from(format!("ordinary.sites.file.{}", action.name()));
        row = row.child(Button::new(id).label(action.label())
            .on_activate(disabled || !form.ready(site,cx), cx.listener(move |this,_,w,cx| {
                form.open(this, w, cx);
            })));
    }
    row
}

pub(super) fn asset_controls<T: SitesScreen>(
    this: &T, page: &SourcePage, index: usize, disabled: bool, cx: &mut Context<T>,
) -> Div {
    let site = this.site_state();
    let mut controls = div().flex().flex_wrap().gap_1();
    let (Some(editor), Some(row)) = (&site.file, page.assets.get(index)) else { return controls; };
    for (action, label) in [
        (Action::Rename, "Rename or move"),
        (Action::MoveAssets, "Move folder assets"),
        (Action::Copy, "Duplicate"),
        (Action::Remove, "Remove"),
    ] {
        if action == Action::MoveAssets && !row.path.contains('/') { continue; }
        let form = Form {
            owner: page.owner.clone(),
            file: row.path.clone(),
            action,
            asset: Some(Asset { editor: editor.clone(), page_id: page.page_id.clone(), bytes: row.bytes }),
            review: None,
        };
        let id = SharedString::from(format!("ordinary.sites.asset.{index}.{}", action.name()));
        let description = if action == Action::MoveAssets {
            format!("{label} from {}", visible_source_path(row.path.rsplit_once('/').map_or("", |(folder, _)| folder)))
        } else {
            format!("{label} asset {}", visible_source_path(&row.path))
        };
        controls = controls.child(Button::new(id).label(label)
            .accessibility_label(description)
            .on_activate(disabled || !form.ready(site,cx), cx.listener(move |this,_,w,cx| {
                form.open(this, w, cx);
            })));
    }
    controls
}

pub(super) fn panel<T: SitesScreen>(
    this: &T, mut panel: Stateful<Div>, form: &Form, cx: &mut Context<T>,
) -> Stateful<Div> {
    let site = this.site_state();
    let busy = site.busy() || this.site_actions_blocked() || this.preview_active();
    let action = form.action;
    let title = match (form.asset.is_some(), action) {
        (true, Action::Copy) => "Duplicate asset",
        (true, Action::Rename) => "Rename or move asset",
        (true, Action::Remove) => "Remove asset",
        _ => action.label(),
    };
    panel = panel.child(div().id("ordinary.sites.file.heading")
        .role(Role::Heading).aria_label(title).child(title));
    if let Some(item) = site.selected.as_ref() {
        panel = panel.child(format!("Local draft · {}", item.title));
    }
    if let Some(asset) = &form.asset {
        panel = panel.child(format!("Asset · {} · {} bytes", visible_source_path(&form.file), asset.bytes))
            .child(format!("The editor will stay on {}.", visible_source_path(&asset.editor)));
    } else if !matches!(action, Action::Add | Action::Page) {
        panel = panel.child(format!("Current file · {}", visible_source_path(&form.file)));
    }
    if action == Action::Search {
        panel = panel.child(Input::new(&site.source_path)
            .aria_label("Exact text in this site's saved files").disabled(busy || site.unknown || form.review.is_some()))
            .child("Search every text file in the saved local draft. Matches are case-sensitive. Images and fonts are excluded.");
        if !form.clean_editor(site,cx) {
            panel = panel.child("Unsaved edits are excluded and will be kept. Save or discard them before opening a match.");
        }
    } else if action == Action::Page {
        let blocked = busy || site.unknown;
        panel = panel
            .child("Choose a new HTML path, for example about/index.html. Existing files stay unchanged.")
            .child(Input::new(&site.source_path).aria_label("New webpage path").disabled(blocked))
            .child(Input::new(&site.page_fields.title).aria_label("Page title").disabled(blocked))
            .child(Textarea::new(&site.page_fields.body).aria_label("Page introduction").disabled(blocked))
            .child(if site.has_styles {
                "The page will link to Home and styles.css. You can edit the HTML after creation."
            } else {
                "The page includes responsive styles and a link to Home. You can edit the HTML after creation."
            });
    } else if action == Action::Inter {
        panel = panel
            .child("Add four files to this saved local draft. The fonts/inter/ folder must be unused.")
            .child("inter-latin-wght-normal.woff2 · 48,256 bytes")
            .child("inter-latin-wght-italic.woff2 · 51,832 bytes")
            .child("LICENSE.txt · 4,477 bytes")
            .child("inter.css · stylesheet")
            .child("Includes Latin Inter normal and italic variable fonts, weights 100–900. Existing files will not be edited or overwritten; the previous draft will be kept in saved versions.")
            .child("To use it, add <link rel=\"stylesheet\" href=\"fonts/inter/inter.css\"> to index.html, then set font-family: 'Inter', sans-serif in your CSS. These edits are not automatic.");
    } else if action == Action::MoveFolder {
        let folder = form.file.rsplit_once('/').map_or("", |(folder,_)| folder);
        panel = panel.child(format!("Move all files under {}/, including subfolders, pages, styles, images and fonts.", visible_source_path(folder)))
            .child("Choose an unused relative folder outside the current folder. Review every destination and select link repairs; other links may need manual updates.")
            .child(Input::new(&site.source_path).aria_label("New folder").disabled(busy || site.unknown || form.review.is_some()))
            .child("The previous draft will be kept in saved versions.");
    } else if action == Action::MoveAssets {
        let folder = form.file.rsplit_once('/').map_or("", |(folder,_)| folder);
        let count = site.source_page.as_ref().map_or(0, |page| page.assets.iter().filter(|asset|
            asset.path.strip_prefix(folder).is_some_and(|tail| tail.starts_with('/'))).count());
        let noun = if count == 1 { "asset" } else { "assets" };
        panel = panel.child(format!("Move {count} {noun} under {}/, including subfolders.", visible_source_path(folder)))
            .child("Choose an unused folder outside the original folder. HTML, CSS, SVG and other text files stay in place.")
            .child(Input::new(&site.source_path)
                .aria_label("New asset folder").disabled(busy || site.unknown || form.review.is_some()))
            .child("Enter a relative folder such as media/photos. Review each destination and choose which links to update. The previous draft will be kept in saved versions.");
    } else if !matches!(action,Action::Remove|Action::Discard) {
        panel = panel.child(Input::new(&site.source_path)
            .aria_label("New site file path").disabled(busy || site.unknown || form.review.is_some()))
            .child(if action == Action::Add {
                "Use a new relative path such as about/index.html, theme.css or app.js. Supported types include HTML, CSS, JS, MJS, JSON, SVG, TXT, XML and web manifests."
            } else {
                "Choose a new relative path of the same file type. Existing files cannot be overwritten."
            });
    }
    if matches!(action, Action::Remove | Action::Rename) {
        panel = panel.child(if form.asset.is_some() {
            "Review references before saving. The search checks exact filenames in text files. Encoded or dynamic links may be missed. The previous draft will be kept in saved versions."
        } else if action == Action::Rename {
            "Check links to this file and links inside it before moving. The previous draft will be saved as a version if needed."
        } else {
            "Links to the current path may break. The previous draft will be saved as a version if needed."
        });
    }
    if matches!(action, Action::Search | Action::Rename | Action::MoveAssets | Action::MoveFolder | Action::Remove) {
        panel = references::panel(this,panel,form,busy,cx);
    }
    let confirm = match action {
        Action::Search => "",
        Action::Add => "Create and open file",
        Action::Page => "Create and open page",
        Action::Inter => "Add Inter files and open stylesheet",
        Action::Copy if form.asset.is_some() => "Save asset copy",
        Action::Copy => "Save and open copy",
        Action::Rename if form.review.as_ref().is_some_and(|v|v.has_repairs()) => "Rename and save selected repairs",
        Action::Rename => "Rename without changing links",
        Action::MoveFolder if form.review.as_ref().is_some_and(|v|v.has_repairs()) => "Move folder and save selected repairs",
        Action::MoveFolder => "Move folder without changing links",
        Action::MoveAssets if form.review.as_ref().is_some_and(|v|v.has_repairs()) =>
            "Move assets and save selected repairs",
        Action::MoveAssets => "Move assets without changing links",
        Action::Remove => "Confirm removal from draft",
        Action::Discard => "Discard and reload",
    };
    if action != Action::Search {
        panel = panel.child(if action == Action::Discard {
            "Reload this file from the saved draft. All unsaved pages of this file will be discarded. Edits in other files will be kept."
        } else {
            "Only the local draft will change."
        });
        let active = form.clone();
        panel = panel.child(Button::new("ordinary.sites.file.confirm").label(confirm)
            .on_activate(busy || !form.ready(site,cx) || form.needs_review(), cx.listener(move |this,_,w,cx| {
                submit(this,&active,w,cx);
            })));
        if action == Action::Discard && !site.message.is_empty() {
            // The saved file may have been deleted or renamed outside the app.
            // Offer an explicit way to abandon the buffer without loading or
            // writing anything, even when the normal reload cannot succeed.
            let active = form.clone();
            panel = panel.child(Button::new("ordinary.sites.file.discard-buffer")
                .label("Discard edits and show the last loaded copy")
                .on_activate(busy || !form.ready(site,cx), cx.listener(move |this,_,w,cx| {
                    if this.site_actions_blocked() || this.preview_active() { return; }
                    let site = this.site_state_mut();
                    if site.source_form.as_ref() != Some(&active) || !active.discarding(site,cx)
                        || site.message.is_empty() || site.composing(w,cx) { return; }
                    let Some(saved) = site.buffers.discard_current() else { return; };
                    site.buffers.invalidate_review();
                    site.source_search.clear(w,cx);
                    site.saved = saved.clone();
                    site.text.update(cx, |field,cx| field.set_value(saved,w,cx));
                    site.source_form = None;
                    site.comparison = None;
                    site.message = "Edits discarded. This copy may be out of date. Reload the site before saving.".into();
                    cx.notify();
                })));
        }
    }
    let active = form.clone();
    panel = panel.child(Button::new("ordinary.sites.file.cancel").label("Back to editor")
        .on_activate(busy,cx.listener(move |this,_,w,cx| {
            let site = this.site_state_mut();
            if site.busy() || site.source_form.as_ref() != Some(&active) || site.composing(w,cx) { return; }
            site.source_form = None;
            site.page_fields.clear(w, cx);
            site.source_path.update(cx,|field,cx|field.set_value("",w,cx));
            if !site.unknown { site.message.clear(); }
            cx.notify();
        })));
    if !site.message.is_empty() {
        panel = panel.child(div().id("ordinary.sites.message").role(Role::Status)
            .aria_label(site.message.clone()).child(site.message.clone()));
    }
    panel
}

fn submit<T: SitesScreen>(this: &mut T, active: &Form, w: &mut Window, cx: &mut Context<T>) {
    if this.site_actions_blocked() || this.preview_active() || active.action == Action::Search { return; }
    let site = this.site_state();
    if site.source_form.as_ref() != Some(active) || !active.ready(site,cx) || active.needs_review()
        || site.composing(w,cx) { return; }
    if active.action == Action::Discard {
        this.reload_local_source(true,w,cx);
        return;
    }
    let destination = site.source_path.read(cx).value().to_string();
    if active.action != Action::Remove && !active.valid_destination(&destination) {
        this.site_state_mut().message = if active.moving_folder() {
            "Enter a new relative folder outside the original folder."
        } else if active.asset.is_some() {
            "Use a new relative path with the same image or font type."
        } else {
            "Enter a different relative file path using forward slashes."
        }.into();
        cx.notify();
        return;
    }
    let owner = &active.owner;
    let mut request = json!({"operation":"changeSource","action":active.action.name(),"file":active.file,
        "destination":destination,"id":owner.id,"revision":owner.revision,"draftHash":owner.draft_hash});
    active.bind_asset(&mut request);
    if active.action == Action::Page {
        if site.page_fields.generated(&destination, site.has_styles, cx).is_none() {
            this.site_state_mut().message = "Choose a new .html or .htm file, enter a title up to 120 characters and keep the introduction under 1,000 characters.".into();
            cx.notify();
            return;
        }
        request["pageTitle"] = json!(site.page_fields.title.read(cx).value().to_string());
        request["pageText"] = json!(site.page_fields.body.read(cx).value().to_string());
        request["hasStyles"] = json!(site.has_styles);
    }
    if let Some(review) = &active.review {
        if !review.bind_repairs(&mut request,&destination,active.asset.is_some()) {
            this.site_state_mut().message = "The destination or file changed. Clear the review and check the links again.".into();
            cx.notify();
            return;
        }
    }
    this.start_site(request,Purpose::ChangeSource { form:active.clone(),destination });
    cx.notify();
}
