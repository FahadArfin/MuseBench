use super::*;
#[path="ordinary_sites_starters.rs"] mod starters;
use gpui_kit::component::{button::ButtonVariants as _, ActiveTheme as _, Selectable as _};
use crate::ordinary_code_actor::SitesTicket;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::platform_runtime::chosen::{Choice,Chooser,SiteFolder,SiteImage,SiteFont};
#[path="ordinary_sites_work_view.rs"] mod work_source;
#[path="ordinary_sites_versions_view.rs"] mod comparison;
#[path="ordinary_sites_history_compare.rs"] mod history_compare;
pub(crate) use comparison::LaunchManifest;
#[path="ordinary_sites_retirement.rs"] mod retirement;
#[path="ordinary_sites_source_form.rs"] mod source_form;
struct FolderDialog {
    chooser:Chooser<SiteFolder>,
    revision:Option<String>,
    replace:Option<SourceOwner>,
    transferring:bool,
}
struct ImageDialog {
    chooser: Chooser<SiteImage>,
    owner: SourceOwner,
    editor: String,
    destination: String,
    transferring: bool,
    invalidated: bool,
}
struct FontDialog {
    chooser: Chooser<SiteFont>,
    owner: SourceOwner,
    editor: String,
    destination: String,
    transferring: bool,
    invalidated: bool,
}
#[path="ordinary_sites_file_buffers.rs"] pub(crate) mod file_buffers;
const SOURCE_BYTES: usize = 64 * 1024;
const SOURCE_PAGE: usize = 8;
const SOURCE_FILES: usize = 200;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Item {
    id: String,
    title: String,
    description: String,
    draft_hash: String,
    #[serde(default)]
    saved_status: Option<SavedStatus>,
}
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum SavedStatus { Draft, Live, Unpublished, Unknown }
impl SavedStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Live => "Live",
            Self::Unpublished => "Unpublished",
            Self::Unknown => "Check status",
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ShelfFilter {
    #[default]
    All,
    Drafts,
    Live,
}
impl ShelfFilter {
    fn includes(self, item: &Item) -> bool {
        match self {
            Self::All => true,
            Self::Drafts => item.saved_status != Some(SavedStatus::Live),
            Self::Live => item.saved_status == Some(SavedStatus::Live),
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct List {
    revision: Option<String>,
    active_id: Option<String>,
    items: Vec<Item>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    #[serde(rename="fileSha1",default)] file_sha1:Option<String>,
    revision: String,
    item: Item,
    text: Option<String>,
    file: Option<String>,
    #[serde(rename = "hasStyles")]
    has_styles: bool,
    #[serde(rename = "localSlug", default)]
    local_slug: Option<String>,
    #[serde(default)]
    restored: Option<comparison::FileRestore>,
}
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SourceOwner {
    id: String,
    revision: String,
    draft_hash: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceFile {
    path: String,
    bytes: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SourcePage {
    owner: SourceOwner,
    offset: usize,
    total: usize,
    page_id: String,
    files: Vec<SourceFile>,
    #[serde(default)]
    assets: Vec<SourceFile>,
    #[serde(default)]
    total_bytes: Option<usize>,
    #[serde(skip)]
    asset_start: usize,
    #[serde(skip)]
    asset_query: String,
    #[serde(skip)]
    asset_kind: u8,
}
impl SourcePage {
    fn visible_assets(&self) -> impl Iterator<Item=(usize, &SourceFile)> {
        self.assets.iter().enumerate().filter(|(_,row)| asset_matches(&row.path, &self.asset_query, self.asset_kind))
    }
    fn visible_asset(&self, path: &str, bytes: usize) -> bool {
        self.visible_assets().skip(self.asset_start).take(SOURCE_PAGE)
            .any(|(_,row)|row.path==path && row.bytes==bytes)
    }
}
fn site_image_destination(path: &str) -> bool {
    valid_source_path(path) && [".png", ".jpg", ".jpeg", ".webp", ".gif"]
        .iter().any(|ext| path.to_ascii_lowercase().ends_with(ext))
}
fn site_image_metadata_format(format: &str) -> bool {
    matches!(format, "png" | "jpeg" | "webp" | "gif")
}
fn asset_matches(path: &str, query: &str, kind: u8) -> bool {
    let lower=path.to_lowercase();
    let image=[".png", ".jpg", ".jpeg", ".webp", ".gif", ".ico", ".avif"].iter().any(|ext|lower.ends_with(ext));
    let font=[".woff", ".woff2", ".ttf", ".otf"].iter().any(|ext|lower.ends_with(ext));
    lower.contains(&query.to_lowercase()) && match kind {0=>true,1=>image,2=>font,_=>false}
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AssetDetails {
    id: String, revision: String, draft_hash: String, file: String, path: String,
    page_id: String, bytes: usize, sha256: String, format: Option<String>,
    width: Option<u32>, height: Option<u32>,
}

// Encode each UTF-8 byte for a relative URL, leaving only unreserved bytes.
fn asset_relative_url(editor: &str, asset: &str) -> String {
    let mut source: Vec<&str> = editor.split('/').collect();
    source.pop();
    let target: Vec<&str> = asset.split('/').collect();
    let shared = source.iter().zip(&target).take_while(|(a,b)| a == b).count();
    let mut parts: Vec<String> = (shared..source.len()).map(|_| "..".to_owned()).collect();
    for part in &target[shared..] {
        let mut encoded = String::new();
        for b in part.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { encoded.push(b as char); }
            else { encoded.push_str(&format!("%{b:02X}")); }
        }
        parts.push(encoded);
    }
    parts.join("/")
}
fn asset_image_snippet(editor: &str, path: &str) -> String {
    // The generated URL contains no HTML metacharacters; an empty alt is
    // deliberate and should be replaced with a description when appropriate.
    format!("<img src=\"{}\" alt=\"\">", asset_relative_url(editor, path))
}

fn font_review_current(review: Option<&(SourceOwner, String, String)>, owner: &SourceOwner, editor: &str, destination: &str) -> bool {
    review.is_some_and(|(held, file, path)| held == owner && file == editor && path == destination)
}

fn asset_font_snippet(editor: &str, path: &str) -> Option<String> {
    if !editor.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("css")) {
        return None;
    }
    let format = match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "woff2" => "woff2", "woff" => "woff", "ttf" => "truetype", "otf" => "opentype",
        _ => return None,
    };
    Some(format!("@font-face {{\n  font-family: \"SiteFont\";\n  src: url(\"{}\") format(\"{}\");\n}}\n\n/* Example: font-family: \"SiteFont\", sans-serif; */", asset_relative_url(editor, path), format))
}

#[cfg(test)]
mod asset_copy_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn static_gif_destination_and_metadata_are_accepted_without_relaxing_paths() {
        assert!(site_image_destination("images/banner.GIF"));
        for path in ["../banner.gif", "images/banner.gif.exe", "images/banner.svg"] {
            assert!(!site_image_destination(path));
        }
        assert!(site_image_metadata_format("gif"));
        assert!(!site_image_metadata_format("svg"));
    }
    #[::core::prelude::v1::test]
    fn asset_filter_intersects_path_and_type() {
        assert!(asset_matches("Images/Hero.PNG", "hero", 1));
        assert!(!asset_matches("Images/Hero.PNG", "hero", 2));
        assert!(asset_matches("fonts/body.WOFF2", "BODY", 2));
        assert!(!asset_matches("fonts/body.WOFF2", "missing", 0));
    }
    #[::core::prelude::v1::test]
    fn font_review_is_bound_to_owner_editor_and_destination() {
        let owner=SourceOwner{id:"site".into(),revision:"one".into(),draft_hash:"hash".into()};
        let review=(owner.clone(),"index.html".to_owned(),"fonts/a.woff2".to_owned());
        assert!(font_review_current(Some(&review), &owner, "index.html", "fonts/a.woff2"));
        let mut changed=owner.clone(); changed.revision="two".into();
        assert!(!font_review_current(Some(&review), &changed, "index.html", "fonts/a.woff2"));
        assert!(!font_review_current(Some(&review), &owner, "page.html", "fonts/a.woff2"));
        assert!(!font_review_current(Some(&review), &owner, "index.html", "fonts/b.woff2"));
        assert!(!font_review_current(None, &owner, "index.html", "fonts/a.woff2"));
    }
    #[::core::prelude::v1::test]
    fn font_snippet_is_css_relative_and_encodes_untrusted_path() {
        assert_eq!(asset_font_snippet("styles/main.CSS", "fonts/é \"%'.WOFF2").unwrap(),
            "@font-face {\n  font-family: \"SiteFont\";\n  src: url(\"../fonts/%C3%A9%20%22%25%27.WOFF2\") format(\"woff2\");\n}\n\n/* Example: font-family: \"SiteFont\", sans-serif; */");
        assert!(asset_font_snippet("index.html", "fonts/a.ttf").is_none());
        assert!(asset_font_snippet("styles/main.css", "fonts/a.ttf.exe").is_none());
        assert!(asset_font_snippet("main.css", "fonts/a.otf").unwrap().contains("format(\"opentype\")"));
    }
    #[::core::prelude::v1::test]
    fn relative_snippet_encodes_url_and_never_injects_markup() {
        assert_eq!(asset_image_snippet("pages/about.html", "images/a &\".png"),
            "<img src=\"../images/a%20%26%22.png\" alt=\"\">");
        assert_eq!(asset_relative_url("index.html", "images/é.png"), "images/%C3%A9.png");
        assert_eq!(asset_relative_url("pages/a.html", "pages/img/x.png"), "img/x.png");
        assert_eq!(asset_relative_url("pages/a.html", "images/a'b%20.png"), "../images/a%27b%2520.png");
    }
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Version {
    pub(crate) id: String,
    pub(crate) number: u64,
    pub(crate) label: Option<String>,
    created_at: Option<String>,
    pub(crate) hash: String,
    file_count: Option<u64>,
    bytes: Option<u64>,
    status: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Versions {
    revision: String,
    item: Item,
    versions: Vec<Version>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VersionSource {
    revision: String,
    item_id: String,
    draft_hash: String,
    version_id: String,
    version_hash: String,
    file: String,
    present: bool,
    text: Option<String>,
}
struct VersionViewer {
    item_id: String,
    draft_hash: String,
    library_revision: String,
    number: u64,
    file: String,
    chunks: Vec<String>,
    page: usize,
    source: Option<String>,
}
enum Purpose {
    List,
    Open {
        owner: SourceOwner,
        file: Option<&'static str>,
    },
    Files {
        owner: SourceOwner,
        offset: usize,
    },
    OpenFile {
        owner: SourceOwner,
        file: String,
        page_id: String,
    },
    Create,
    Folder{ replace:Option<SourceOwner> },
    ImageImport { owner: SourceOwner, editor: String, destination: String },
    FontImport { owner: SourceOwner, editor: String, destination: String },
    AssetDetails { owner: SourceOwner, editor: String, page_id: String, path: String, bytes: usize },
    WorkPage { query: String },
    WorkReview{id:String,revision:Option<String>},
    WorkCopy{revision:Option<String>},
    Save,
    ChangeSource { form: source_form::Form, destination: String },
    References { form: source_form::Form, destination: String },
    OpenMatch { form: source_form::Form, file: String, query: String },
    Reopen { owner:SourceOwner,file:String,discard:bool },
    ResumeBuffer { owner: SourceOwner, file: String },
    PreviewSource { owner: SourceOwner, file: String },
    Metadata { id: String, hash: String, title: String, description: String, slug: Option<String> },
    Versions {
        from_preview: bool,
        id: String,
        revision: String,
        hash: String,
    },
    VersionSave {
        id: String,
        hash: String,
        label: String,
        previous: Vec<Version>,
    },
    RetireReview { request: retirement::Request },
    VersionRetire { request: retirement::Request },
    CompareVersion { owner: SourceOwner, version: Version },
    VersionDiff { review: String, file: String },
    RestoreDraft { owner: SourceOwner, hash: String, part: Option<comparison::FileRestore> },
    VersionRead {
        id: String,
        revision: String,
        hash: String,
        version_id: String,
        version_hash: String,
        number: u64,
        file: String,
    },
}
pub(crate) struct SitesUi {
    pub(crate) export_pending: bool,
    pub(crate) local_editor:bool,
    buffers:file_buffers::Buffers,
    pub(super) expanded: bool,
    pub title: Entity<InputState>,
    pub(crate) description: Entity<TextareaState>,
    pub search: Entity<InputState>,
    pub(crate) work_search: Entity<InputState>,
    pub text: Entity<TextareaState>,
    source_search: file_controls::Search,
    source_path: Entity<InputState>,
    image_destination: Entity<InputState>,
    font_destination: Entity<InputState>,
    font_review: Option<(SourceOwner, String, String)>,
    asset_search: Entity<InputState>,
    source_form: Option<source_form::Form>,
    page_fields: source_form::PageFields,
    pub metadata_title: Entity<InputState>,
    pub metadata_slug: Entity<InputState>,
    saved_slug: Option<String>,
    pub metadata_description: Entity<TextareaState>,
    pub(crate) version_label: Entity<InputState>,
    pub(crate) version_filter: Entity<InputState>,
    comparison_filter: Entity<InputState>,
    versions: Option<(String, Vec<Version>)>,
    retirement: Option<retirement::Review>,
    history_compare: Option<history_compare::HistoryCompare>,
    version_viewer: Option<VersionViewer>,
    comparison: Option<comparison::Comparison>,
    ticket: Option<(Purpose, SitesTicket)>,
    folder: Option<FolderDialog>,
    image_dialog: Option<ImageDialog>,
    font_dialog: Option<FontDialog>,
    work:work_source::WorkUi,
    confirm_replace: Option<SourceOwner>,
    revision: Option<Option<String>>,
    items: Vec<Item>,
    shelf_filter: ShelfFilter,
    selected: Option<Item>,
    file: Option<String>,
    has_styles: bool,
    source_page: Option<SourcePage>,
    asset_details: Option<AssetDetails>,
    template: &'static str,
    show_description: bool,
    saved: String,
    pub(crate) unknown: bool,
    pub(crate) message: String,
}
impl SitesUi {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            export_pending: false,
            local_editor:false,buffers:Default::default(),            expanded: true,
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search sites")),
            work_search: cx.new(|cx| InputState::new(window,cx).placeholder("Search saved Work by title")
                .validate(|s,_|s.encode_utf16().count()<=500 && !s.chars().any(char::is_control))),
            title: cx.new(|cx| InputState::new(window, cx).placeholder("Give your site a title")),
            description: cx.new(|cx| TextareaState::new(window, cx)
                .auto_grow(2, 5).placeholder("Describe your new site (optional)")),
            text: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(6, 15)
                    .placeholder("Saved site source")
            }),
            source_search: file_controls::Search::new(window,cx),
            source_path: cx.new(|cx| InputState::new(window,cx).placeholder("about/index.html")
                .validate(|path,_|path.encode_utf16().count() <= 512)),
            asset_search: cx.new(|cx| InputState::new(window,cx).placeholder("Search asset path")
                .validate(|s,_|s.encode_utf16().count()<=512 && !s.chars().any(char::is_control))),
            image_destination: cx.new(|cx| InputState::new(window,cx).placeholder("images/photo.png")
                .validate(|path,_|path.encode_utf16().count() <= 512)),
            font_destination: cx.new(|cx| InputState::new(window,cx).placeholder("fonts/site.woff2")
                .validate(|path,_|path.encode_utf16().count() <= 512)),
            font_review: None,
            source_form: None,
            page_fields: source_form::PageFields::new(window, cx),
            saved_slug: None,
            metadata_slug: cx.new(|cx| InputState::new(window,cx).placeholder("Site address")),
            metadata_title: cx.new(|cx| InputState::new(window, cx).placeholder("Site title")),
            metadata_description: cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 4).placeholder("Site description")),
            version_label: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Version name")
                    .validate(|s, _| s.encode_utf16().count() <= 160 && !s.contains('\0'))
            }),
            version_filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter saved versions")
                .validate(|s,_| s.encode_utf16().count() <= 160 && !s.chars().any(char::is_control))),
            comparison_filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter comparison paths")
                .validate(|s,_| s.encode_utf16().count() <= 512 && !s.chars().any(char::is_control))),
            versions: None,
            retirement: None,
            history_compare: None,
            version_viewer: None,
            comparison: None,
            ticket: None,
            folder:None,image_dialog:None,font_dialog:None,confirm_replace:None,work:Default::default(),
            revision: None,
            items: vec![],
            shelf_filter: ShelfFilter::All,
            selected: None,
            file: None,
            has_styles: false,
            source_page: None,
            asset_details: None,
            template: "blank",
            show_description: false,
            saved: String::new(),
            unknown: false,
            message: String::new(),
        }
    }
    pub(crate) fn preview_owner(&self, cx: &App) -> Option<(String,String,String)> {
        if self.busy() || self.unknown || self.retirement.is_some() || self.selected_dirty(cx) { return None; }
        let item=self.selected.as_ref()?;let revision=self.revision.as_ref()?.as_ref()?;
        Some((item.id.clone(),revision.clone(),item.draft_hash.clone()))
    }
    pub(crate) fn return_from_preview(
        &mut self, actor: &dyn SitesRequests, selection: super::sites_preview::Owner,
        target: super::sites_preview::EditorDestination, window: &mut Window, cx: &mut App,
    ) {
        use super::sites_preview::EditorDestination;
        if !self.local_editor || self.preview_owner(cx).as_ref() != Some(&selection)
            || self.composing(window, cx)
        {
            self.message = "The selected draft changed. Reopen the preview before continuing.".into();
            return;
        }
        let (id, revision, hash) = selection;
        match target {
            EditorDestination::Source(file) => {
                let owner = SourceOwner { id, revision, draft_hash: hash };
                if !self.listed_source_current(&owner) { return; }
                // Resolve through the existing bounded editable file list. No
                // path supplied by the rendered HTML is used for file access.
                self.start(actor, json!({"operation":"resumeBuffer","id":owner.id,
                    "revision":owner.revision,"draftHash":owner.draft_hash,"file":file}),
                    Purpose::PreviewSource { owner, file });
            }
            EditorDestination::Versions => {
                self.start(actor, json!({"operation":"versions","revision":revision,"id":id,"draftHash":hash}),
                    Purpose::Versions { from_preview:true, id, revision, hash });
            }
        }
    }
    pub(crate) fn generation_selection(&self, cx: &App) -> Option<(String,String,String)> {
        if !self.local_editor || self.dirty(cx) || self.version_viewer.is_some()
            || self.comparison.is_some() || self.confirm_replace.is_some() {
            return None;
        }
        self.preview_owner(cx)
    }

    pub(crate) fn reopen_generated_site(&mut self, actor: &dyn SitesRequests, id: &str) -> bool {
        let Some(revision) = self.revision.clone().flatten() else { return false; };
        let Some(item) = self.items.iter().find(|item| item.id == id) else { return false; };
        let owner = SourceOwner { id: id.to_owned(), revision, draft_hash: item.draft_hash.clone() };
        self.open_source(actor, owner, None);
        self.busy()
    }

    pub(crate) fn load_list(&mut self, actor: &dyn SitesRequests) {
        self.start(actor, json!({"operation":"list"}), Purpose::List);
    }
    pub fn busy(&self) -> bool {
        self.ticket.is_some() || self.folder.is_some() || self.image_dialog.is_some() || self.font_dialog.is_some() || self.export_pending
    }
    pub(crate) fn has_saved_sites(&self) -> bool { !self.items.is_empty() }
    pub(crate) fn can_export_saved(&self, cx: &App) -> bool {
        self.local_editor && !self.items.is_empty() && !self.unknown
            && !self.busy() && !self.dirty(cx)
    }
    pub fn dirty(&self,cx:&App)->bool{
        self.source_form.is_some() || self.source_edited(cx) || self.buffers.other_dirty()>0 || self.other_edits(cx)
    }
    // Closing the window must still account for every parked edit. A save,
    // restore or preview only consumes the files belonging to the selected site.
    fn selected_unsaved(&self, cx: &App) -> usize {
        self.source_edited(cx) as usize + self.selected.as_ref().map_or(0, |item|
            self.buffers.parked_files().filter(|(id, _, _)| *id == &item.id).count())
    }
    fn selected_dirty(&self, cx: &App) -> bool {
        self.managing_file() || self.selected_unsaved(cx) > 0 || self.other_edits(cx)
    }
    pub(crate) fn managing_file(&self) -> bool { self.source_form.is_some() }
    fn source_edited(&self,cx:&App)->bool{
        let field=self.text.read(cx).value();
        if self.local_editor{self.buffers.current_dirty(field.as_ref())}
        else{self.selected.is_some() && field.as_ref()!=self.saved}
    }
    fn other_edits(&self,cx:&App)->bool{
        !self.title.read(cx).value().is_empty()
            || !self.description.read(cx).value().is_empty()
            || !self.version_label.read(cx).value().is_empty()
            || self.metadata_dirty(cx)
    }
    fn switch_blocked(&self,cx:&App)->bool{self.managing_file()||self.other_edits(cx)||if self.local_editor{self.buffers.can_park(self.text.read(cx).value().as_ref()).is_err()}else{self.source_edited(cx)}}
    fn source_limit(&self)->usize{if self.local_editor{file_buffers::FILE_BYTES}else{SOURCE_BYTES}}
    fn metadata_dirty(&self, cx: &App) -> bool {
        self.saved_slug.as_ref().is_some_and(|s|self.metadata_slug.read(cx).value().as_ref()!=s.as_str()) || self.selected.as_ref().is_some_and(|item| self.metadata_title.read(cx).value().as_ref()!=item.title.as_str() || self.metadata_description.read(cx).value().as_ref()!=item.description.as_str())
    }
    pub(crate) fn launch_selection(&self)->Option<(String,String,String)>{
        if self.unknown || self.retirement.is_some() || self.managing_file() { return None; }
        let owner=self.source_owner()?;
        Some((owner.id,owner.revision,owner.draft_hash))
    }
    pub(crate) fn launch_info(&self, cx: &App) -> Option<LaunchDraft> {
        let item = self.selected.as_ref()?;
        let unsaved = self.selected_unsaved(cx);
        Some(LaunchDraft {
            title: visible_source_path(&item.title),
            description: visible_source_path(&item.description),
            unsaved,
            other_edits: self.buffers.parked_files().any(|(id, _, _)| id != &item.id),
            metadata: self.metadata_dirty(cx),
            may_be_hosted: self.saved_slug.is_none() || self.items.iter().any(|row|
                row.id == item.id && matches!(row.saved_status, Some(SavedStatus::Live | SavedStatus::Unpublished))),
        })
    }

    pub(crate) fn capture_launch_version(
        &mut self, actor: &dyn SitesRequests, selection: &(String, String, String),
        previous: &[Version], w: &mut Window, cx: &mut App,
    ) -> bool {
        if !self.local_editor || self.busy() || self.launch_selection().as_ref() != Some(selection)
            || self.composing(w, cx) || self.launch_info(cx).is_none_or(|info| !info.can_capture())
            || previous.len() >= 30 || !previous.iter().all(valid_version)
            || previous.first().is_some_and(|row| row.hash == selection.2)
        {
            return false;
        }
        let (id, revision, hash) = selection;
        let Some(number) = next_version_number(previous) else { return false; };
        let mut label = site_label(self.version_label.read(cx).value().as_ref()).to_owned();
        if label.is_empty() { label = format!("Version {number}"); }
        self.start(actor, json!({"operation":"saveVersion","revision":revision,"id":id,
            "draftHash":hash,"label":label,"expectedLatest":previous.first().map(|row|&row.id)}),
            Purpose::VersionSave { id:id.clone(), hash:hash.clone(), label, previous:previous.to_vec() });
        self.ticket.is_some()
    }

    pub(crate) fn captured_launch_version(
        &self, before: &(String, String, String), previous: &[Version],
    ) -> Option<Version> {
        let (id, revision, hash) = self.launch_selection()?;
        let (saved_revision, rows) = self.versions.as_ref()?;
        let (latest, prior) = rows.split_first()?;
        (id == before.0 && hash == before.2 && revision != before.1 && &revision == saved_revision
            && latest.hash == hash && prior == previous && Some(latest.number) == next_version_number(previous))
            .then(|| latest.clone())
    }
    pub(crate) fn can_revisit_site(&self, id: &str) -> bool {
        !self.unknown && self.revision.as_ref().is_some_and(Option::is_some)
            && self.items.iter().any(|item| item.id == id)
    }
    fn source_owner(&self) -> Option<SourceOwner> {
        let item = self.selected.as_ref()?;
        Some(SourceOwner {
            id: item.id.clone(),
            draft_hash: item.draft_hash.clone(),
            revision: self.revision.as_ref()?.as_ref()?.clone(),
        })
    }

    fn listed_source_current(&self, owner: &SourceOwner) -> bool {
        self.revision.as_ref().and_then(Option::as_deref) == Some(owner.revision.as_str())
            && self.items.iter().any(|item| item.id == owner.id && item.draft_hash == owner.draft_hash)
    }

    fn source_page_current(&self, owner: &SourceOwner, page_id: &str) -> bool {
        self.source_owner().as_ref() == Some(owner)
            && self.source_page.as_ref().is_some_and(|page| page.owner == *owner && page.page_id == page_id)
    }

    fn open_source(&mut self, actor: &dyn SitesRequests, owner: SourceOwner, file: Option<&'static str>) {
        let mut params = json!({"operation":"open","revision":owner.revision,"id":owner.id,"draftHash":owner.draft_hash});
        if let Some(file) = file {
            params["file"] = json!(file);
        }
        self.source_page = None;
        self.start(actor, params, Purpose::Open { owner, file });
    }

    fn request_source_page(&mut self, actor: &dyn SitesRequests, owner: SourceOwner, offset: usize) {
        self.source_page = None;
        self.start(
            actor,
            json!({"operation":"files","revision":owner.revision,"id":owner.id,"draftHash":owner.draft_hash,"offset":offset}),
            Purpose::Files { owner, offset },
        );
    }

    fn draft_source_from_version(&self) -> Option<&str> {
        let version = self.version_viewer.as_ref()?;
        let selected = self.selected.as_ref()?;
        let source = version.source.as_deref()?;
        (self.revision.as_ref()?.as_deref() == Some(version.library_revision.as_str())
            && version.item_id == selected.id
            && version.draft_hash == selected.draft_hash
            && self.file.as_deref() == Some(version.file.as_str())
            && source != (if self.local_editor{self.buffers.full().unwrap_or(&self.saved)}else{&self.saved})).then_some(source)
    }
    pub fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.title
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.description.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.source_search.composing(window, cx)
            || self.work.page.is_some() && self.work_search.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
            || self.source_page.is_some() && self.asset_search.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
            || self.image_destination.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
            || self.font_destination.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
            || self.source_form.is_some() && (self.source_path.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
                || self.page_fields.composing(window, cx))
            || self
                .text
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .version_label
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.comparison.is_some() && self.comparison_filter.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
            || self.local_editor && self.version_filter.update(cx, |v,cx| v.marked_text_range(window,cx).is_some())
            || self.metadata_slug.update(cx, |v,cx|v.marked_text_range(window,cx).is_some())
            || self.metadata_title.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.metadata_description.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
    }
    fn start(&mut self, actor: &dyn SitesRequests, params: Value, purpose: Purpose) {
        if self.busy() || self.unknown || self.managing_file() != matches!(purpose,
            Purpose::ChangeSource { .. } | Purpose::References { .. } | Purpose::OpenMatch { .. }) {
            return;
        }
        self.confirm_replace=None;
        self.retirement=None;
        self.history_compare=None;
        if !matches!(purpose, Purpose::VersionRead { .. } | Purpose::VersionDiff { .. }) {
            self.comparison = None;
        } else if let Some(compare) = &mut self.comparison {
            compare.cancel_restore();
            if !matches!(purpose, Purpose::VersionDiff { .. }) {
                compare.clear_diff();
            }
        }
        if !matches!(purpose,Purpose::WorkPage{..}|Purpose::WorkReview{..}|Purpose::WorkCopy{..}){self.work=Default::default();}
        match actor.sites_request(params) {
            Ok(t) => self.ticket = Some((purpose, t)),
            Err(_) => self.message = "Local Sites is unavailable.".into(),
        }
    }
    pub(crate) fn invalidate_image(&mut self) {
        self.font_review = None;
        if let Some(dialog) = &mut self.font_dialog {
            if !dialog.invalidated {
                dialog.invalidated = true;
                if dialog.transferring {
                    dialog.chooser.finish();
                    if self.ticket.is_some() {
                        self.unknown = true;
                        self.message = "Font import outcome may be unknown. Reopen Sites and check the draft.".into();
                    } else { dialog.transferring = false; }
                }
            }
        }
        if let Some(dialog) = &mut self.image_dialog {
            if !dialog.invalidated {
                dialog.invalidated = true;
                if dialog.transferring {
                    dialog.chooser.finish();
                    if self.ticket.is_some() {
                        self.unknown = true;
                        self.message = "Image import outcome may be unknown. Reopen Sites and check the draft.".into();
                    } else {
                        dialog.transferring = false;
                    }
                }
            }
        }
    }
    pub(crate) fn poll_folder(&mut self,actor:&crate::ordinary_code_actor::LocalSitesActor,active:bool,window:&mut Window,cx:&mut App)->bool{
        if let Some(mut dialog)=self.image_dialog.take() {
            if dialog.transferring && self.ticket.is_none() {
                if !dialog.invalidated { dialog.chooser.finish(); }
                dialog.transferring = false;
            }
            let current=active && !dialog.invalidated && self.source_owner().as_ref()==Some(&dialog.owner) && self.file.as_deref()==Some(dialog.editor.as_str())
                && !self.unknown && !self.selected_dirty(cx) && !self.composing(window,cx)
                && self.image_destination.read(cx).value().as_ref()==dialog.destination.as_str();
            if !current && !dialog.invalidated {
                dialog.invalidated = true;
                if dialog.transferring {
                    dialog.chooser.finish();
                    self.unknown = true;
                    self.message = "Image import outcome may be unknown. Reopen Sites and check the draft.".into();
                }
            }
            let changed=match dialog.chooser.poll(current,window,cx) {
                Choice::Pending=>false,
                Choice::Closed=>{
                    if dialog.transferring && self.ticket.is_some() {
                        self.image_dialog=Some(dialog);
                    }
                    return true;
                },
                Choice::Cancelled=>{if !dialog.transferring { self.message="Image selection cancelled.".into(); } true},
                Choice::Selected(file,grant)=>{
                    let params=json!({"id":dialog.owner.id,"revision":dialog.owner.revision,
                        "draftHash":dialog.owner.draft_hash,"file":dialog.editor,"destination":dialog.destination});
                    match actor.import_image(params,file,grant) {
                        Ok(ticket)=>{self.ticket=Some((Purpose::ImageImport { owner:dialog.owner.clone(), editor:dialog.editor.clone(), destination:dialog.destination.clone() },ticket));
                            dialog.transferring=true;self.message="Adding the chosen image…".into();},
                        Err(_)=>{self.message="Could not read the chosen image.".into();dialog.chooser.finish();}
                    }
                    true
                }
            };
            self.image_dialog=Some(dialog);
            return changed;
        }
        if let Some(mut dialog)=self.font_dialog.take() {
            if dialog.transferring && self.ticket.is_none() {
                if !dialog.invalidated { dialog.chooser.finish(); }
                dialog.transferring = false;
            }
            let current=active && !dialog.invalidated && self.source_owner().as_ref()==Some(&dialog.owner)
                && self.file.as_deref()==Some(dialog.editor.as_str()) && !self.unknown && !self.selected_dirty(cx)
                && !self.composing(window,cx) && self.font_destination.read(cx).value().as_ref()==dialog.destination.as_str();
            if !current && !dialog.invalidated {
                dialog.invalidated = true;
                if dialog.transferring {
                    dialog.chooser.finish(); self.unknown = true;
                    self.message = "Font import outcome may be unknown. Reopen Sites and check the draft.".into();
                }
            }
            let changed=match dialog.chooser.poll(current,window,cx) {
                Choice::Pending=>false,
                Choice::Closed=>{
                    if dialog.transferring && self.ticket.is_some() { self.font_dialog=Some(dialog); }
                    return true;
                },
                Choice::Cancelled=>{if !dialog.transferring { self.message="Font selection cancelled.".into(); } true},
                Choice::Selected(file,grant)=>{
                    let params=json!({"id":dialog.owner.id,"revision":dialog.owner.revision,
                        "draftHash":dialog.owner.draft_hash,"file":dialog.editor,"destination":dialog.destination});
                    match actor.import_font(params,file,grant) {
                        Ok(ticket)=>{self.ticket=Some((Purpose::FontImport { owner:dialog.owner.clone(), editor:dialog.editor.clone(), destination:dialog.destination.clone() },ticket));
                            dialog.transferring=true;self.message="Adding the chosen font…".into();},
                        Err(_)=>{self.message="Could not read the chosen font.".into();dialog.chooser.finish();}
                    }
                    true
                }
            };
            self.font_dialog=Some(dialog);
            return changed;
        }
        let Some(mut dialog)=self.folder.take()else{return false};
        let current=self.revision.as_ref()==Some(&dialog.revision) && !self.unknown && !self.selected_dirty(cx) && !self.composing(window,cx)
            && dialog.replace.as_ref().is_none_or(|target|self.source_owner().as_ref()==Some(target));
        if dialog.transferring && self.ticket.is_none(){dialog.chooser.finish();dialog.transferring=false;}
        let changed=match dialog.chooser.poll(current || dialog.transferring,window,cx){
            Choice::Pending=>false,
            Choice::Closed=>return true,
            Choice::Cancelled=>{self.message="Site folder selection cancelled.".into();true}
            Choice::Selected(dir,grant)=>{
                let replace=dialog.replace.as_ref().map(|s|(s.id.clone(),s.draft_hash.clone()));
                match actor.import_folder(dialog.revision.clone(),replace,dir,grant){
                    Ok(t)=>{self.ticket=Some((Purpose::Folder{replace:dialog.replace.clone()},t));dialog.transferring=true;self.message="Reading the chosen site folder…".into();}
                    Err(_)=>{self.message="Could not open the chosen site folder.".into();dialog.chooser.finish();}
                }
                true
            }
        };
        self.folder=Some(dialog);changed
    }
    pub fn poll(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let Some((purpose, ticket)) = self.ticket.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.ticket = Some((purpose, ticket));
            return false;
        };
        match (purpose, result) {
            (Purpose::AssetDetails { owner, editor, page_id, path, bytes }, result) => {
                let accepted = result.ok().and_then(|v| serde_json::from_value::<AssetDetails>(v).ok())
                    .filter(|v| self.local_editor && !self.unknown && !self.selected_dirty(cx)
                        && !self.composing(window,cx) && self.source_page_current(&owner,&page_id)
                        && self.file.as_deref()==Some(editor.as_str())
                        && self.source_page.as_ref().is_some_and(|page| page.visible_asset(&path,bytes))
                        && v.id==owner.id && v.revision==owner.revision && v.draft_hash==owner.draft_hash
                        && v.file==editor && v.path==path && v.page_id==page_id && v.bytes==bytes
                        && valid_hash(&v.sha256)
                        && match (&v.format,v.width,v.height) {
                            (None,None,None)=>true,
                            (Some(f),Some(w),Some(h))=>site_image_metadata_format(f.as_str())
                                && w>0 && h>0 && (w as u64)*(h as u64)<=16_000_000,
                            _=>false,
                        });
                self.message = if accepted.is_some() { "Showing saved asset details." } else { "Could not verify the saved asset. Browse the draft again." }.into();
                self.asset_details = accepted;
            }
            (Purpose::References { form, .. } | Purpose::ChangeSource { form, .. }, Err(HostError::Stale))
                if form.manages_asset() && self.source_form.as_ref() == Some(&form) => {
                // The file list grants access to a particular saved bundle.
                // Retire both the grant and any selected repairs together.
                self.source_page = None;
                self.source_form = None;
                self.source_path.update(cx, |field,cx| field.set_value("",window,cx));
                self.message = "The saved site changed. Reopen it and browse its files again before changing assets.".into();
            }
            (Purpose::References { form, .. }, Err(HostError::Rejected)) if form.moving_folder() => {
                self.message = "Could not review this move. Choose an unused folder outside the original folder and keep each resulting path within 512 characters and 16 levels.".into();
            }
            (Purpose::References { form,destination }, result) => {
                if !self.composing(window,cx) && form.review_result(self,&destination,result,cx) {
                    self.message.clear();
                } else {
                    self.message = "Could not verify this search. Check the file path and reopen the saved draft if it changed.".into();
                }
            }
            (Purpose::VersionDiff { review, file }, Ok(value)) => {
                self.version_viewer = None;
                let owner = self.source_owner();
                let accepted = self.comparison.as_mut().is_some_and(|data|
                    data.accept_diff(owner.as_ref(),&review,&file,value));
                self.message = if accepted {
                    "Showing the saved draft and the selected version. Unsaved edits are excluded."
                } else {
                    "The file comparison could not be verified. Compare the version again."
                }.into();
            }
            (Purpose::CompareVersion { owner, version }, Ok(value)) => {
                self.comparison_filter.update(cx, |field,cx| field.set_value("",window,cx));
                self.version_viewer = None;
                self.comparison = serde_json::from_value::<comparison::Comparison>(value)
                    .ok().filter(|data| data.matches(self, &owner, &version));
                self.message = if self.comparison.is_some() {
                    "Compared every saved file with the current draft on disk."
                } else {
                    "Could not match the saved version to the selected draft."
                }.into();
            }
            (Purpose::Save,Err(HostError::Stale|HostError::Conflict)) if self.local_editor=>{
                self.buffers.invalidate_review();
                self.message="The saved source changed. Reload this file to compare it with your edits.".into();
            }
            (Purpose::WorkPage{query},Ok(value))=>{
                self.work.review=None;
                self.work.query=query;
                self.work.page=serde_json::from_value::<work_source::WorkPage>(value).ok().filter(|p|p.items.len()<=50
                    && p.next.as_ref().is_none_or(|c|c.len()==32 && c.bytes().all(|v|v.is_ascii_hexdigit()))
                    && p.items.iter().all(|r|work_source::valid_row(&r.id,&r.title,&r.kind)));
                self.message=if self.work.page.is_some(){"Choose a Work artifact."}else{"The saved Work list could not be verified."}.into();
            }
            (Purpose::WorkReview{id,revision},Ok(value))=>{
                self.work.review=serde_json::from_value::<work_source::Review>(value).ok().filter(|r|
                    self.revision.as_ref()==Some(&revision) && r.id==id && valid_hash(&r.digest) && r.sources<=20
                    && work_source::valid_row(&r.id,&r.title,&r.kind)
                    && self.work.page.as_ref().is_some_and(|p|p.items.iter().any(|row|row.id==id && row.kind==r.kind)));
                self.message=if self.work.review.is_some(){"Review the saved artifact before creating the site."}else{"The Work artifact changed."}.into();
            }
            (Purpose::Files { owner, offset }, Ok(value)) => {
                self.asset_search.update(cx, |input,cx| input.set_value("",window,cx));
                self.asset_details = None;
                self.source_page = serde_json::from_value::<SourcePage>(value).ok().filter(|page| {
                    page.owner == owner
                        && self.source_owner().as_ref() == Some(&owner)
                        && page.offset == offset
                        && !self.switch_blocked(cx)
                        && !self.composing(window, cx)
                        && valid_source_page_limited(page,self.source_limit())
                });
                self.message = if self.source_page.is_some() {
                    "Saved source files loaded."
                } else {
                    "The file list could not be verified."
                }.into();
            }
            (
                Purpose::VersionRead {
                    id,
                    revision,
                    hash,
                    version_id,
                    version_hash,
                    number,
                    file,
                },
                Ok(value),
            ) => {
                let valid = serde_json::from_value::<VersionSource>(value)
                    .ok()
                    .filter(|v| {
                        v.revision == revision
                            && v.item_id == id
                            && v.draft_hash == hash
                            && v.version_id == version_id
                            && v.version_hash == version_hash
                            && v.file == file
                            && v.present == v.text.is_some()
                            && v.text.as_ref().is_none_or(|s| s.len() <= self.source_limit())
                            && self.revision.as_ref() == Some(&Some(revision.clone()))
                            && self
                                .selected
                                .as_ref()
                                .is_some_and(|s| s.id == id && s.draft_hash == hash)
                            && self.versions.as_ref().is_some_and(|(r, rows)| {
                                r == &revision
                                    && rows
                                        .iter()
                                        .any(|row| row.id == version_id && row.hash == version_hash)
                            })
                    });
                if let Some(v) = valid {
                    let chunks = accessible_message_chunks(v.text.as_deref().unwrap_or(""));
                    self.version_viewer = Some(VersionViewer {
                        item_id: id,
                        draft_hash: hash,
                        library_revision: revision,
                        number,
                        file,
                        chunks,
                        page: 0,
                        source: v.text,
                    });
                    self.message =
                        "Saved version opened read-only; current edits are retained.".into();
                } else {
                    self.version_viewer = None;
                    self.message = "Saved version could not be verified.".into();
                }
            }
            (Purpose::RetireReview { request }, Ok(value)) => {
                retirement::accept_review(self,request,value,cx);
            }
            (kind @ (Purpose::Versions { .. } | Purpose::VersionSave { .. } | Purpose::VersionRetire { .. }), Ok(value)) => {
                let checked = serde_json::from_value::<Versions>(value)
                    .ok()
                    .filter(|v| {
                        valid_hash(&v.revision)
                            && valid_item(&v.item)
                            && v.versions.len() <= 30
                            && v.versions.iter().all(valid_version)
                    })
                    .filter(|v| match &kind {
                        Purpose::Versions { id, revision, hash, .. } => {
                            v.item.id == *id
                                && v.item.draft_hash == *hash
                                && v.revision == *revision
                        }
                        Purpose::VersionSave {
                            id,
                            hash,
                            label,
                            previous,
                        } => {
                            v.item.id == *id
                                && v.item.draft_hash == *hash
                                && v.versions.len() == previous.len() + 1
                                && v.versions[1..] == previous[..]
                                && v.versions.first().is_some_and(|n| {
                                    n.hash == *hash
                                        && n.label.as_deref() == Some(label.as_str())
                                        && n.status.as_deref() == Some("saved")
                                        && Some(n.number) == (if self.local_editor { next_version_number(previous) } else { Some(previous.len() as u64 + 1) })
                                })
                        }
                        Purpose::VersionRetire { request } => request.matches_postimage(self,v),
                        _ => false,
                    });
                if let Some(v) = checked {
                    let saving = matches!(kind, Purpose::VersionSave { .. });
                    let retiring = matches!(kind, Purpose::VersionRetire { .. });
                    self.revision = Some(Some(v.revision.clone()));
                    self.versions = Some((v.revision, v.versions));
                    self.selected = Some(v.item);
                    if saving || retiring {
                        if self.local_editor {
                            if let Some(position) = self.items.iter().position(|item| {
                                self.selected.as_ref().is_some_and(|sel|sel.id==item.id)
                            }) {
                                let first = self.items.remove(position);
                                self.items.insert(0, first);
                            }
                        }
                        self.version_viewer = None;
                        self.source_page = None;
                        self.version_label
                            .update(cx, |f, cx| f.set_value(String::new(), window, cx));
                    }
                    self.message = if retiring {
                        "The reviewed version was retired. Its file bundle remains on disk."
                    } else if saving {
                        "Local version saved and verified."
                    } else if let Purpose::Versions { from_preview:true, hash, .. } = &kind {
                        let versions = self.versions.as_ref().expect("loaded versions");
                        if versions.1.first().is_some_and(|row| &row.hash == hash) {
                            "The newest local version already matches the previewed draft."
                        } else if versions.1.len() >= 30 {
                            "All 30 saved version slots are in use."
                        } else {
                            self.version_label.update(cx, |field,cx| field.focus(window,cx));
                            "Review the previewed draft and choose Save to create a local version. The name is optional."
                        }
                    } else {
                        "Local versions loaded."
                    }
                    .into();
                } else {
                    self.unknown = matches!(kind, Purpose::VersionSave { .. } | Purpose::VersionRetire { .. });
                    self.source_page = None;
                    self.versions = None;
                    self.version_viewer = None;
                    self.source_page = None;
                    self.message = "Version result could not be verified.".into();
                }
            }
            (Purpose::List, Ok(value)) => match serde_json::from_value::<List>(value) {
                Ok(v)
                    if v.items.len() <= 50
                        && v.items.iter().all(valid_item)
                        && v.revision.as_ref().is_none_or(|v| valid_hash(v)) =>
                {
                    self.versions = None;
                    self.version_viewer = None;
                    let _ = v.active_id;
                    if self.selected.is_some() && self.revision.as_ref() != Some(&v.revision) {
                        if self.switch_blocked(cx) || self.composing(window,cx) {
                            self.message = "Sites changed. Review your edit before reloading.".into();
                            return true;
                        }
                        if self.local_editor {
                            if let Err(message)=self.buffers.park(self.text.read(cx).value().as_ref()){self.message=message.into();return true;}
                        }
                        self.selected = None;
                        self.file = None;
                        self.source_page = None;
                        self.has_styles = false;
                        self.saved.clear();
                        self.text.update(cx, |field,cx| field.set_value(String::new(),window,cx));
                    }
                    self.revision = Some(v.revision);
                    self.items = v.items;
                    self.message = "Saved local sites loaded.".into();
                }
                _ => self.message = "Saved Sites could not be verified.".into(),
            },
            (kind, Ok(value)) => match serde_json::from_value::<Open>(value) {
                Ok(v)
                    if valid_hash(&v.revision)
                        && valid_item(&v.item)
                        && v.restored.is_some() == matches!(&kind,Purpose::RestoreDraft{part:Some(_),..})
                        && v.file.is_some() == v.text.is_some()
                        && (!self.local_editor || v.file.is_none() || !matches!(kind,Purpose::Open{..}|Purpose::OpenFile{..}|Purpose::Reopen{..}|Purpose::ResumeBuffer{..}|Purpose::PreviewSource{..}|Purpose::OpenMatch{..}|Purpose::ChangeSource{..}|Purpose::Save) || v.file_sha1.as_ref().is_some_and(|h|h.len()==40 && h.bytes().all(|b|b.is_ascii_digit() || matches!(b,b'a'..=b'f'))))
                        && v.file.as_deref().is_none_or(valid_source_path)
                        && v.text.as_ref().is_none_or(|text| text.len() <= self.source_limit())
                        && match &kind {
                            Purpose::Open { owner, file } => {
                                self.listed_source_current(owner)
                                    && v.matches(owner)
                                    && !self.switch_blocked(cx) && !self.composing(window, cx)
                                    && match file {
                                        Some(file) => v.file.as_deref() == Some(*file),
                                        None => v.file.as_deref().is_none_or(|file| file == "index.html"),
                                    }
                            }
                            Purpose::OpenFile { owner, file, page_id } => {
                                self.source_page_current(owner, page_id)
                                    && v.matches(owner) && v.file.as_deref() == Some(file.as_str())
                                    && !self.switch_blocked(cx) && !self.composing(window, cx)
                            }
                            Purpose::Reopen{owner,file,discard} => self.local_editor
                                && self.source_owner().as_ref()==Some(owner) && v.item.id==owner.id
                                && self.file.as_deref()==Some(file.as_str()) && v.file==self.file
                                && !self.other_edits(cx) && !self.composing(window,cx)
                                && (!*discard || self.source_form.as_ref().is_some_and(|f|f.discarding(self,cx))),
                            Purpose::PreviewSource { owner, file } => self.local_editor
                                && self.source_owner().as_ref() == Some(owner) && self.listed_source_current(owner)
                                && v.matches(owner) && v.file.as_deref() == Some(file.as_str())
                                && !self.selected_dirty(cx) && !self.composing(window, cx),
                            Purpose::ResumeBuffer { owner, file } => self.local_editor
                                && self.listed_source_current(owner) && v.matches(owner)
                                && v.file.as_deref() == Some(file.as_str())
                                && self.buffers.parked_files().any(|(id, path, _)|id == &owner.id && path == file)
                                && !self.switch_blocked(cx) && !self.composing(window, cx),
                            Purpose::WorkCopy{revision}=>self.revision.as_ref()==Some(revision) && self.work.review.is_some()
                                && v.file.as_deref().is_none_or(|f|f=="index.html") && !self.items.iter().any(|i|i.id==v.item.id)
                                && !self.selected_dirty(cx) && !self.composing(window,cx),
                            Purpose::Folder{replace}=>v.file.as_deref().is_none_or(|f|f=="index.html") && !self.selected_dirty(cx) && !self.composing(window,cx)
                                && match replace{Some(target)=>self.source_owner().as_ref()==Some(target) && v.item.id==target.id,
                                None=>!self.items.iter().any(|i|i.id==v.item.id)},
                            Purpose::ImageImport { owner, editor, destination } => self.local_editor
                                && self.source_owner().as_ref()==Some(owner) && self.file.as_deref()==Some(editor.as_str())
                                && self.image_destination.read(cx).value().as_ref()==destination.as_str()
                                && !self.unknown && !self.selected_dirty(cx) && !self.composing(window,cx)
                                && v.item.id==owner.id && v.item.draft_hash!=owner.draft_hash
                                && v.revision!=owner.revision && v.file.as_deref()==Some(editor.as_str())
                                && v.text.as_deref()==self.buffers.full()
                                && v.file_sha1.as_ref().is_some_and(|h|h.len()==40 && h.bytes().all(|b|b.is_ascii_digit() || matches!(b,b'a'..=b'f'))),
                            Purpose::FontImport { owner, editor, destination } => self.local_editor
                                && self.source_owner().as_ref()==Some(owner) && self.file.as_deref()==Some(editor.as_str())
                                && self.font_destination.read(cx).value().as_ref()==destination.as_str()
                                && !self.unknown && !self.selected_dirty(cx) && !self.composing(window,cx)
                                && v.item.id==owner.id && v.item.draft_hash!=owner.draft_hash
                                && v.revision!=owner.revision && v.file.as_deref()==Some(editor.as_str())
                                && v.text.as_deref()==self.buffers.full()
                                && v.file_sha1.as_ref().is_some_and(|h|h.len()==40 && h.bytes().all(|b|b.is_ascii_digit() || matches!(b,b'a'..=b'f'))),
                            Purpose::RestoreDraft { owner, hash, part } => self.local_editor
                                && self.source_owner().as_ref() == Some(owner) && !self.selected_dirty(cx)
                                && !self.composing(window,cx) && v.item.id == owner.id
                                && v.revision != owner.revision && v.item.draft_hash != owner.draft_hash
                                && v.file_sha1.as_ref().is_some_and(|sha| sha.len()==40 && sha.bytes().all(|b|b.is_ascii_hexdigit()))
                                && match part {
                                    Some(expected) => expected.accepts(&v,hash),
                                    None => v.item.draft_hash == *hash && v.file.as_deref() == Some("index.html"),
                                },
                            Purpose::Create => v.file.as_deref() == Some("index.html")
                                && (!self.local_editor || (
                                    v.item.title == site_label(self.title.read(cx).value().as_ref())
                                    && v.item.description == site_label(self.description.read(cx).value().as_ref())
                                    && !self.items.iter().any(|item| item.id == v.item.id)
                                )),
                            Purpose::ChangeSource { form, destination } => form.accepts(self,destination,&v,cx)
                                && !self.composing(window,cx),
                            Purpose::OpenMatch { form,file,query } => form.accepts_match(self,file,query,&v,cx)
                                && !self.composing(window,cx),
                            Purpose::Save => {
                                self.selected.as_ref().is_some_and(|s| v.item.id == s.id)
                                    && v.file.is_some() && v.file == self.file
                                    && if self.local_editor{v.text.as_deref()==self.buffers.full()}else{v.text.as_deref()==Some(self.text.read(cx).value().as_ref())}
                            }
                            Purpose::Metadata { id, hash, title, description, slug } => {
                                v.item.id == *id && v.item.draft_hash == *hash
                                    && v.item.title == *title && v.item.description == *description
                                    && slug.as_ref().is_none_or(|s|v.local_slug.as_ref()==Some(s) && self.metadata_slug.read(cx).value().as_ref()==s.as_str())
                                    && self.selected.as_ref().is_some_and(|s| s.id == *id && s.draft_hash == *hash)
                                    && v.file == self.file && v.text.as_deref().unwrap_or("") == (if self.local_editor{self.buffers.full().unwrap_or(&self.saved)}else{&self.saved})
                                    && self.text.read(cx).value().as_ref() == self.saved
                                    && self.metadata_title.read(cx).value().as_ref() == title.as_str()
                                    && self.metadata_description.read(cx).value().as_ref() == description.as_str()
                            }
                            Purpose::List
                            | Purpose::AssetDetails { .. }
                            | Purpose::References { .. }
                            | Purpose::CompareVersion { .. }
                            | Purpose::VersionDiff { .. }
                            | Purpose::Files { .. }
                            | Purpose::Versions { .. }
                            | Purpose::VersionSave { .. } | Purpose::RetireReview { .. } | Purpose::VersionRetire { .. } => false,
                            Purpose::VersionRead { .. } | Purpose::WorkPage{..} | Purpose::WorkReview { .. } => false,
                        } =>
                {
                    self.versions = None;
                    self.version_viewer = None;
                    self.comparison = None;
                    if self.selected.as_ref().is_none_or(|item| item.id != v.item.id) {
                        self.version_filter.update(cx, |field,cx| field.set_value("",window,cx));
                    }
                    self.source_search.clear(window,cx);
                    if self.source_form.take().is_some() {
                        self.page_fields.clear(window, cx);
                        self.source_path.update(cx, |field,cx|field.set_value("",window,cx));
                    }
                    if !matches!(kind, Purpose::OpenFile { .. }) {
                        self.source_page = None;
                    }
                    let disk=v.text.unwrap_or_default();
                    let visible=if self.local_editor{
                        let prior=self.text.read(cx).value().to_string();
                        let reset = matches!(kind,Purpose::Save | Purpose::Reopen{discard:true,..});
                        if !reset {if let Err(message)=self.buffers.park(&prior){self.message=message.into();return true;}}
                        if let Some(file)=&v.file{
                            let hash=v.file_sha1.unwrap_or_else(||sha1_smol::Sha1::from(disk.as_bytes()).digest().to_string());
                            self.buffers.open(&v.item.id,file,disk,hash,reset)
                        }else{String::new()}
                    }else{disk};
                    self.revision=Some(Some(v.revision));
                    self.file=v.file;
                    self.has_styles=v.has_styles;
                    self.saved=visible.clone();
                    self.text.update(cx,|field,cx|field.set_value(visible,window,cx));
                    if let Some(position) = self.items.iter().position(|item| item.id == v.item.id) {
                        let mut listed = v.item.clone();
                        listed.saved_status = self.items[position].saved_status;
                        self.items[position] = listed;
                        if self.local_editor && matches!(kind, Purpose::Metadata{..} | Purpose::Save | Purpose::ChangeSource{..} | Purpose::Folder{..} | Purpose::ImageImport{..} | Purpose::FontImport{..} | Purpose::RestoreDraft{..}) {
                            let first = self.items.remove(position);
                            self.items.insert(0, first);
                        }
                    } else if matches!(kind, Purpose::Create|Purpose::Folder{replace:None}|Purpose::WorkCopy{..}) {
                        if self.local_editor {
                            let mut created = v.item.clone();
                            created.saved_status = Some(SavedStatus::Draft);
                            self.items.insert(0,created);
                            self.shelf_filter = ShelfFilter::All;
                            self.search.update(cx,|field,cx|field.set_value("",window,cx));
                        } else {
                            self.items.push(v.item.clone());
                        }
                    }
                    self.selected = Some(v.item.clone());
                    self.saved_slug = v.local_slug;
                    self.metadata_slug.update(cx, |f,cx|f.set_value(self.saved_slug.clone().unwrap_or_default(),window,cx));
                    self.metadata_title.update(cx, |f, cx| f.set_value(v.item.title.clone(), window, cx));
                    self.metadata_description.update(cx, |f, cx| f.set_value(v.item.description.clone(), window, cx));
                    if matches!(kind, Purpose::Create) {
                        self.title
                            .update(cx, |f, cx| f.set_value(String::new(), window, cx));
                        self.description
                            .update(cx, |f, cx| f.set_value(String::new(), window, cx));
                    }
                    self.message = match kind {
                        Purpose::Open { .. } if self.file.is_none() => "index.html exceeds 64 KiB. Browse saved source files to open a smaller file.",
                        Purpose::Open { .. } | Purpose::OpenFile { .. } => "Local source opened.",
                        Purpose::WorkCopy{..}=>{self.work=Default::default();"Work artifact copied to a local site."},
                        Purpose::Folder{replace:None}=>"Local site folder imported.",
                        Purpose::Folder{replace:Some(_)}=>"Draft files replaced. Saved versions were preserved.",
                        Purpose::ImageImport { .. } => { self.image_destination.update(cx,|f,cx|f.set_value("",window,cx)); "Image added to the saved draft." },
                        Purpose::FontImport { .. } => { self.font_destination.update(cx,|f,cx|f.set_value("",window,cx)); self.font_review=None; "Font added to the saved draft." },
                        Purpose::RestoreDraft{part:Some(ref files),..} if files.selected() => "Applied the selected changes to the local draft. Unselected files were kept. The previous draft is in saved versions.",
                        Purpose::RestoreDraft{part:Some(_),..}=>"One file restored. Other draft files were kept. The previous draft is in saved versions.",
                        Purpose::RestoreDraft{..}=>"Local draft restored. The previous files remain in saved versions. The published site is unchanged.",
                        Purpose::Create => "Local site created and verified.",
                        Purpose::Metadata { .. } => "Site settings saved and verified.",
                        Purpose::Reopen { discard:true,.. } => "File reloaded. Other unsaved files were kept.",
                        Purpose::Reopen { .. } => "Current saved file reviewed. Your edits are still available.",
                        Purpose::PreviewSource { .. } => {
                            self.text.update(cx, |field,cx| field.focus(window,cx));
                            "Previewed page opened in the local editor."
                        }
                        Purpose::ResumeBuffer { .. } => "Unsaved source reopened. Review the draft before saving.",
                        Purpose::OpenMatch { query,.. } => {
                            if let Ok(hit) = self.buffers.search(&self.saved,0..0,&query,"",file_buffers::SourceAction::Next) {
                                self.source_search.show_match(query,hit.status,window,cx);
                                self.saved = hit.page.clone();
                                self.text.update(cx,|input,cx| {
                                    input.set_value(hit.page,window,cx);
                                    input.focus(window,cx);
                                    input.set_selected_range(hit.selection,cx);
                                });
                            }
                            "Opened a matching file from the saved draft."
                        }
                        Purpose::ChangeSource { form, .. } => form.completed(),
                        _ => "Local source saved and verified.",
                    }
                    .into();
                }
                _ => {
                    self.source_page = None;
                    self.unknown = matches!(kind, Purpose::Create | Purpose::WorkCopy{..} | Purpose::Folder{..} | Purpose::ImageImport{..} | Purpose::FontImport{..} | Purpose::RestoreDraft { .. } | Purpose::Save | Purpose::ChangeSource{..} | Purpose::Metadata { .. } | Purpose::Open { .. } | Purpose::OpenFile { .. } | Purpose::ResumeBuffer { .. } | Purpose::PreviewSource { .. } | Purpose::OpenMatch { .. });
                    self.message = "Sites result could not be verified. Your edits are retained.".into()
                }
            },
            (Purpose::VersionRetire { .. }, Err(HostError::UnknownOutcome | HostError::Disconnected)) => {
                self.unknown = true;
                self.retirement = None;
                self.message = "Retirement outcome could not be confirmed. Reopen Sites and check saved versions before another action.".into();
            }
            (
                Purpose::Create | Purpose::WorkCopy{..} | Purpose::Folder{..} | Purpose::ImageImport{..} | Purpose::FontImport{..} | Purpose::RestoreDraft { .. } | Purpose::Save | Purpose::ChangeSource{..} | Purpose::Metadata { .. } | Purpose::VersionSave { .. },
                Err(HostError::UnknownOutcome | HostError::Disconnected),
            ) => {
                self.unknown = true;
                self.message =
                    "Save outcome is unknown. Keep this text and review the site before retrying."
                        .into();
            }
            (Purpose::RetireReview { .. } | Purpose::VersionRetire { .. }, Err(_)) => {
                self.retirement = None;
                self.message = "This version cannot be retired. The current draft, newest recovery version and publication choices are protected. Reload versions before trying again.".into();
            }
            (Purpose::Folder{replace:Some(_)}, Err(HostError::Conflict)) => {
                self.message = "All 30 version slots are full. Replacing files needs a recovery version. The previous draft was kept.".into();
            }
            (Purpose::ImageImport { .. }, Err(_)) if self.unknown => {},
            (Purpose::ImageImport { .. }, Err(error)) if !self.unknown => {
                self.message = match error {
                    HostError::Stale => "The site changed. Reopen the draft before adding an image.",
                    HostError::Conflict => "A file already exists at that path. Choose an unused path.",
                    _ => "Could not add the image. Check its format and unused destination. Animated GIFs are not supported. Each image must be at most 5 MiB and site size limits apply.",
                }.into();
            }
            (Purpose::FontImport { .. }, Err(_)) if self.unknown => {},
            (Purpose::FontImport { .. }, Err(error)) if !self.unknown => {
                self.font_review = None;
                self.message = match error {
                    HostError::Stale => "The site changed. Reopen the draft before adding a font.",
                    HostError::Conflict => "The destination exists or the saved-version limit was reached. Check the path and version history.",
                    _ => "Could not add the font. Check its type, size and unused destination.",
                }.into();
            }
            (Purpose::ChangeSource { .. }, Err(error)) => {
                self.message = match error {
                    HostError::Conflict => "All 30 version slots are full. This change needs a recovery version.",
                    HostError::Stale => "The site changed. Return to the editor and reopen the draft.",
                    _ => "Could not save the file. Check the path, file type, and limits of 200 files and 25 MiB per site.",
                }.into();
            }
            (Purpose::WorkPage{..},Err(_))=>{
                self.work=Default::default();
                self.message="The Work list changed or could not be read. Reopen Start from Work to refresh it.".into();
            }
            (Purpose::WorkReview{..}|Purpose::WorkCopy{..},Err(_))=>{
                self.work.review=None;
                self.message="The saved Work artifact could not be copied. Review it again before retrying.".into();
            }
            (Purpose::RestoreDraft{part:Some(_),..},Err(HostError::Rejected))=>{
                self.message = "Could not restore the selected files. Check for a conflicting path and the limits of 200 files and 25 MiB per site.".into();
            }
            (Purpose::CompareVersion{..}|Purpose::VersionDiff{..}|Purpose::RestoreDraft{..},Err(_))=>{
                self.comparison = None;
                self.message = "The draft or saved version could not be opened. Reload the site and compare the files again.".into();
            }
            (_, Err(_)) => {
                self.source_page = None;
                self.message =
                    "Sites changed or the request was unavailable. Your text is retained.".into()
            }
        }
        true
    }
}
impl Open {
    fn matches(&self, owner: &SourceOwner) -> bool {
        self.revision == owner.revision && self.item.id == owner.id && self.item.draft_hash == owner.draft_hash
    }
}

fn site_label(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
}
fn valid_source_path(path: &str) -> bool {
    !path.is_empty() && path.encode_utf16().count() <= 512
        && path.split('/').all(|part| !part.is_empty() && !part.starts_with('.'))
        && !path.chars().any(|c| c.is_ascii_control() || "\\:%?#<>\"|*".contains(c))
}

fn valid_source_text(text: &str) -> bool {
    text.len() <= SOURCE_BYTES
        && !text.starts_with('\u{feff}')
        && !text.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}'..='\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'))
}

fn valid_source_page(page:&SourcePage)->bool{valid_source_page_limited(page,SOURCE_BYTES)}
fn valid_source_page_limited(page: &SourcePage,limit:usize) -> bool {
    page.total <= SOURCE_FILES
        && page.assets.len() <= SOURCE_FILES - page.total
        && page.total_bytes.is_none_or(|n|n <= 25 * 1024 * 1024)
        && page.assets.iter().all(|asset|valid_source_path(&asset.path) && asset.bytes <= file_buffers::FILE_BYTES)
        && page.assets.windows(2).all(|pair|pair[0].path.encode_utf16().cmp(pair[1].path.encode_utf16()).is_lt())
        && (page.offset == 0 || page.offset < page.total)
        && page.offset % SOURCE_PAGE == 0
        && page.files.len() == (page.total - page.offset).min(SOURCE_PAGE)
        && page.page_id.len() == 36
        && page.page_id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && page.files.iter().all(|file| valid_source_path(&file.path) && file.bytes <= limit)
        && page.files.windows(2).all(|pair| pair[0].path.encode_utf16().cmp(pair[1].path.encode_utf16()).is_lt())
}

pub(super) fn visible_source_path(path: &str) -> String {
    let mut display = String::new();
    for character in path.chars() {
        if character.is_control() || matches!(character, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            display.extend(character.escape_default());
        } else {
            display.push(character);
        }
    }
    display
}
fn valid_hash(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(crate) struct LaunchDraft {
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) unsaved: usize,
    pub(crate) other_edits: bool,
    pub(crate) metadata: bool,
    pub(crate) may_be_hosted: bool,
}
impl LaunchDraft {
    pub(crate) fn can_capture(&self) -> bool {
        self.unsaved == 0 && !self.metadata
    }
}
/// The query affects only list visibility. Explicit vN/Version N matches one
/// immutable ordinal; plain text matches the saved label and numeric ordinal.
pub(crate) fn version_matches(version: &Version, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() { return true; }
    let explicit = query.strip_prefix("version ").or_else(|| query.strip_prefix('v'));
    if let Some(number) = explicit.filter(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())) {
        return number.parse::<u64>().ok() == Some(version.number);
    }
    version.number.to_string() == query || version.label.as_deref().unwrap_or("Unnamed").to_lowercase().contains(&query)
}

pub(crate) fn next_version_number(previous: &[Version]) -> Option<u64> {
    previous.iter().map(|row|row.number).max().unwrap_or(0).checked_add(1)
        .filter(|number| *number <= 9_007_199_254_740_991)
}
pub(crate) fn valid_version(v: &Version) -> bool {
    v.id.len() == 36
        && v.id.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) {
            b == b'-'
        } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) })
        && v.number > 0
        && v.number <= 9_007_199_254_740_991
        && v.label.as_ref().is_none_or(|s| s.len() <= 640)
        && v.created_at.as_ref().is_none_or(|s| s.len() <= 64)
        && valid_hash(&v.hash)
        && v.file_count.is_none_or(|n| n <= 200)
        && v.bytes.is_none_or(|n| n <= 25 * 1024 * 1024)
        && v.status.as_ref().is_none_or(|s| s.len() <= 40)
}
fn valid_item(v: &Item) -> bool {
    v.id.len() == 36
        && v.title.len() <= 640
        && v.description.len() <= 8000
        && valid_hash(&v.draft_hash)
}
pub(crate) trait SitesRequests {
    fn refresh_editor(&self,_site:String,_file:String)->Result<SitesTicket,HostError>{Err(HostError::Rejected)}
    fn sites_request(&self, params: Value) -> Result<SitesTicket, HostError>;
}
#[cfg(not(feature = "standalone"))]
impl SitesRequests for OrdinaryCodeActor {
    fn sites_request(&self, params: Value) -> Result<SitesTicket, HostError> {
        OrdinaryCodeActor::sites_request(self,params)
    }
}
impl SitesRequests for crate::ordinary_code_actor::LocalSitesActor {
    fn refresh_editor(&self,site:String,file:String)->Result<SitesTicket,HostError>{self.editor_reopen(site,file)}
    fn sites_request(&self, params: Value) -> Result<SitesTicket, HostError> { self.request(params) }
}

pub(crate) trait SitesScreen: Sized + 'static {
    fn site_state(&self) -> &SitesUi;
    fn site_state_mut(&mut self) -> &mut SitesUi;
    fn site_request_parts(&mut self) -> (&mut SitesUi, &dyn SitesRequests);
    fn site_actions_blocked(&self) -> bool;
    fn has_full_sites(&self) -> bool;
    fn preview_active(&self) -> bool;
    fn open_site_preview(&mut self, owner:(String,String,String)) -> bool;
    fn prepare_site_version(&mut self, _version: Version, _w: &mut Window, _cx: &mut Context<Self>) {}
}
#[cfg(not(feature = "standalone"))]
impl SitesScreen for OrdinaryCodeView {
    fn site_state(&self) -> &SitesUi { &self.sites }
    fn site_state_mut(&mut self) -> &mut SitesUi { &mut self.sites }
    fn site_request_parts(&mut self) -> (&mut SitesUi,&dyn SitesRequests) { (&mut self.sites,&self.actor) }
    fn site_actions_blocked(&self) -> bool { self.closing || self.actor_stopped }
    fn has_full_sites(&self) -> bool { true }
    fn preview_active(&self) -> bool { self.sites_preview.active() }
    fn open_site_preview(&mut self, owner:(String,String,String)) -> bool {self.sites_preview.open(&self.actor, owner).is_ok()}
}

trait SitesActions: SitesScreen {
    fn start_site(&mut self, params:Value, purpose:Purpose) {
        if self.site_actions_blocked() { return; }
        let (state,owner)=self.site_request_parts();
        state.start(owner,params,purpose);
    }
    fn open_saved_site(&mut self, selection:SourceOwner, file:Option<&'static str>) {
        if self.site_actions_blocked() { return; }
        let (state,owner)=self.site_request_parts();
        state.open_source(owner,selection,file);
    }
    fn load_site_files(&mut self,selection:SourceOwner,offset:usize) {
        if self.site_actions_blocked() { return; }
        let (state,owner)=self.site_request_parts();
        state.request_source_page(owner,selection,offset);
    }

    fn choose_site_folder(&mut self,replace:bool,window:&mut Window,cx:&mut Context<Self>){
        if self.has_full_sites() || !self.can_change_site_source(window,cx) || self.site_state().selected_dirty(cx){return;}
        let state=self.site_state_mut();
        let Some(revision)=state.revision.clone()else{return;};
        let target=if replace {
            let Some(owner)=state.source_owner()else{return;};
            if state.confirm_replace.as_ref()!=Some(&owner){state.confirm_replace=Some(owner);cx.notify();return;}
            Some(owner)
        }else{None};
        state.confirm_replace=None;
        state.work=Default::default();
        match Chooser::open(window,cx){
            Ok(chooser)=>state.folder=Some(FolderDialog{chooser,revision,replace:target,transferring:false}),
            Err(_)=>state.message="Windows could not open the site folder picker.".into(),
        }
        cx.notify();
    }

    fn choose_site_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_full_sites() || !self.can_change_site_source(window,cx) || self.site_state().selected_dirty(cx) { return; }
        let state=self.site_state_mut();
        let (Some(owner),Some(editor))=(state.source_owner(),state.file.clone()) else { return; };
        let destination=state.image_destination.read(cx).value().to_string();
        if !site_image_destination(&destination) {
            state.message="Enter an unused PNG, JPEG, WebP or static GIF destination path.".into();cx.notify();return;
        }
        match Chooser::open(window,cx) {
            Ok(chooser)=>state.image_dialog=Some(ImageDialog {chooser,owner,editor,destination,transferring:false,invalidated:false}),
            Err(_)=>state.message="Windows could not open the image picker.".into(),
        }
        cx.notify();
    }

    fn review_site_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_full_sites() || !self.can_change_site_source(window,cx) || self.site_state().selected_dirty(cx) { return; }
        let state=self.site_state_mut();
        let (Some(owner),Some(editor))=(state.source_owner(),state.file.clone()) else { return; };
        let destination=state.font_destination.read(cx).value().to_string();
        if !crate::ordinary_code_actor::LocalSitesActor::font_destination(&destination) {
            state.font_review=None; state.message="Enter a valid unused WOFF, WOFF2, TTF or OTF path.".into();cx.notify();return;
        }
        state.font_review=Some((owner,editor,destination)); state.message.clear(); cx.notify();
    }
    fn choose_site_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_full_sites() || !self.can_change_site_source(window,cx) || self.site_state().selected_dirty(cx) { return; }
        let state=self.site_state_mut();
        let (Some(owner),Some(editor))=(state.source_owner(),state.file.clone()) else { return; };
        let destination=state.font_destination.read(cx).value().to_string();
        if !font_review_current(state.font_review.as_ref(), &owner, &editor, &destination)
            || !crate::ordinary_code_actor::LocalSitesActor::font_destination(&destination) { state.font_review=None;cx.notify();return; }
        state.font_review=None;
        match Chooser::open(window,cx) {
            Ok(chooser)=>state.font_dialog=Some(FontDialog {chooser,owner,editor,destination,transferring:false,invalidated:false}),
            Err(_)=>state.message="Windows could not open the font picker.".into(),
        }
        cx.notify();
    }

    fn can_change_site_source(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.site_actions_blocked() && !self.preview_active()
            && !self.site_state().busy() && !self.site_state().unknown
            && !self.site_state().switch_blocked(cx) && !self.site_state().composing(window, cx)
    }

    fn saved_site_files(&self, owner: &SourceOwner, blocked: bool, cx: &mut Context<Self>) -> Div {
        let state = self.site_state();
        let Some(page) = state.source_page.as_ref().filter(|page| page.owner == *owner) else {
            let owner = owner.clone();
            return div().child(Button::new("ordinary.sites.files.show")
                .label(if state.local_editor { "Browse saved source files and assets" } else { "Browse saved source files" })
                .on_activate(blocked, cx.listener(move |this, _, window, cx| {
                    if this.can_change_site_source(window, cx) && this.site_state().source_owner().as_ref() == Some(&owner) {
                        this.load_site_files(owner.clone(), 0);
                        cx.notify();
                    }
                })));
        };
        if page.files.is_empty() {
            return div().child("No editable text files were found.");
        }
        let mut files = div()
            .id("ordinary.sites.files")
            .role(Role::Group)
            .aria_label(if state.local_editor{"Saved source files up to 5 MiB"}else{"Saved source files up to 64 KiB"})
            .max_h(px(224.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (index, row) in page.files.iter().enumerate() {
            let owner = owner.clone();
            let page_id = page.page_id.clone();
            let file = row.path.clone();
            let display = visible_source_path(&file);
            let editing = state.file.as_ref() == Some(&file);
            let unsaved = if editing {
                state.source_edited(cx)
            } else {
                state.buffers.parked_files().any(|(site, path, _)| site == &owner.id && path == &file)
            };
            let label = if state.local_editor {
                let status = if unsaved { " · unsaved edits" } else if editing { " · open" } else { "" };
                format!("{display} · {} saved bytes{status}", row.bytes)
            } else { display };
            files = files.child(Button::new(SharedString::from(format!("ordinary.sites.source-file.{index}")))
                .accessibility_label(format!("Open saved source {label}"))
                .label(label)
                .on_activate(blocked || editing, cx.listener(move |this, _, window, cx| {
                    if this.can_change_site_source(window, cx) && this.site_state().source_page_current(&owner, &page_id) {
                        this.start_site(json!({"operation":"openFile","revision":owner.revision,"id":owner.id,"draftHash":owner.draft_hash,"pageId":page_id,"file":file}),
                            Purpose::OpenFile { owner: owner.clone(), file: file.clone(), page_id: page_id.clone() },
                        );
                        cx.notify();
                    }
                })));
        }
        let mut browser = div().flex().flex_col().gap_1()
            .child(format!("Saved source files {}–{} of {}", page.offset + 1, page.offset + page.files.len(), page.total))
            .child(files);
        if let Some(bytes) = page.total_bytes {
            let summary = format!("Saved draft · {} files · {bytes} bytes · {} binary assets · {} unsaved source edits",
                page.total + page.assets.len(), page.assets.len(), state.selected_unsaved(cx));
            browser = browser.child(div().id("ordinary.sites.files.summary")
                .role(Role::Label).aria_value(summary.clone()).child(summary));
        }
        if state.local_editor && !self.has_full_sites() {
            browser = browser.child(Input::new(&state.image_destination).aria_label("New image path in the site").disabled(blocked))
                .child(Button::new("ordinary.sites.image.import").label("Choose image to add")
                    .on_activate(blocked || state.file.is_none() || state.selected_dirty(cx),
                        cx.listener(|this,_,window,cx|this.choose_site_image(window,cx))))
                .child("Add one PNG, JPEG, WebP or static GIF up to 5 MiB at an unused path. Animated GIFs are not supported. Save or discard edits first. Original image metadata is retained; remove sensitive metadata before adding it.");
        }
        if state.local_editor && !self.has_full_sites() {
            let review = state.source_owner().zip(state.file.clone()).is_some_and(|(owner, editor)|
                font_review_current(state.font_review.as_ref(), &owner, &editor, state.font_destination.read(cx).value().as_ref()));
            browser = browser.child(Input::new(&state.font_destination).aria_label("New font path in the site").disabled(blocked))
                .child(Button::new("ordinary.sites.font.review").label("Review font addition")
                    .on_activate(blocked || state.file.is_none() || state.selected_dirty(cx),cx.listener(|this,_,w,cx|this.review_site_font(w,cx))))
                .child("Choose a trusted WOFF, WOFF2, TTF or OTF file up to 5 MiB for an unused path. Font bytes are copied as-is and are not sanitized. Confirm you have rights to embed and publish the font. The previous draft is kept in saved versions; no CSS is edited.");
            if review {
                browser=browser.child(Button::new("ordinary.sites.font.confirm").label("Confirm and choose font")
                    .on_activate(blocked || state.selected_dirty(cx),cx.listener(|this,_,w,cx|this.choose_site_font(w,cx))));
            }
        }
        if !page.assets.is_empty() {
            let rows = page.visible_assets().collect::<Vec<_>>();
            let end = (page.asset_start + SOURCE_PAGE).min(rows.len());
            let owner_key=owner.clone(); let page_key=page.page_id.clone();
            let old_query=page.asset_query.clone(); let old_kind=page.asset_kind; let old_offset=page.asset_start;
            browser=browser.child(Input::new(&state.asset_search).aria_label("Search saved asset names and paths").disabled(blocked))
                .child(Button::new("ordinary.sites.assets.search").label("Search assets").on_activate(blocked,
                    cx.listener(move |this,_,window,cx| {
                        if !this.can_change_site_source(window,cx) { return; }
                        let site=this.site_state_mut();
                        let query=site.asset_search.read(cx).value().to_string();
                        if !site.source_page_current(&owner_key,&page_key) { return; }
                        if let Some(p)=site.source_page.as_mut().filter(|p|p.asset_query==old_query && p.asset_kind==old_kind && p.asset_start==old_offset) {
                            p.asset_query=query; p.asset_start=0; site.asset_details=None; cx.notify();
                        }
                    })));
            for (id,label,kind) in [("ordinary.sites.assets.all","All assets",0),("ordinary.sites.assets.images","Images",1),("ordinary.sites.assets.fonts","Fonts",2)] {
                let owner=owner.clone(); let page_id=page.page_id.clone(); let old_query=page.asset_query.clone();
                let old_kind=page.asset_kind; let old_offset=page.asset_start;
                browser=browser.child(Button::new(id).label(if kind==old_kind {format!("Selected: {label}")} else {label.into()})
                    .on_activate(blocked || kind==old_kind,cx.listener(move |this,_,window,cx| {
                        if !this.can_change_site_source(window,cx) { return; }
                        let site=this.site_state_mut();
                        if !site.source_page_current(&owner,&page_id) { return; }
                        if let Some(p)=site.source_page.as_mut().filter(|p|p.asset_query==old_query && p.asset_kind==old_kind && p.asset_start==old_offset) {
                            p.asset_kind=kind;p.asset_start=0;site.asset_details=None;cx.notify();
                        }
                    })));
            }
            let owner_key=owner.clone();let page_key=page.page_id.clone();let old_query=page.asset_query.clone();let old_kind=page.asset_kind;let old_offset=page.asset_start;
            browser=browser.child(Button::new("ordinary.sites.assets.clear").label("Clear asset filters").on_activate(blocked,
                cx.listener(move |this,_,window,cx| {
                    if !this.can_change_site_source(window,cx) { return; }
                    let site=this.site_state_mut();
                    if !site.source_page_current(&owner_key,&page_key) { return; }
                    if let Some(p)=site.source_page.as_mut().filter(|p|p.asset_query==old_query && p.asset_kind==old_kind && p.asset_start==old_offset) {
                        p.asset_query.clear();p.asset_kind=0;p.asset_start=0;site.asset_details=None;
                        site.asset_search.update(cx,|input,cx|input.set_value("",window,cx));cx.notify();
                    }
                })));

            if state.local_editor {
                browser = browser.child(if rows.is_empty() { "No saved assets match these filters.".into() } else { format!("Images and fonts {}–{} of {}", page.asset_start + 1, end, rows.len()) });
                if state.file.is_none() {
                    browser = browser.child("Open a source file first to manage assets.");
                } else if state.selected_unsaved(cx) != 0 || state.other_edits(cx) {
                    browser = browser.child("Save or discard your edits before changing assets.");
                }
            }
            for &(index,row) in rows.iter().take(end).skip(page.asset_start) {
                let label = format!("{} · {} bytes{}", visible_source_path(&row.path), row.bytes,
                    if state.local_editor { "" } else { " · read-only" });
                browser = browser.child(div().id(SharedString::from(format!("ordinary.sites.asset.{index}")))
                    .role(Role::Label).aria_value(label.clone()).child(label));
                if state.local_editor {
                    if let Some(editor) = state.file.clone() {
                        let owner = owner.clone();
                        let page_id = page.page_id.clone();
                        let path = row.path.clone();
                        let bytes = row.bytes;
                        let disabled = blocked || state.selected_dirty(cx);
                        let key_owner=owner.clone(); let key_editor=editor.clone(); let key_page=page_id.clone(); let key_path=path.clone();
                        browser = browser.child(Button::new(SharedString::from(format!("ordinary.sites.asset.{index}.details")))
                            .label("Review asset details").accessibility_label(format!("Review details for {}",visible_source_path(&path)))
                            .on_activate(disabled,cx.listener(move |this,_,window,cx| {
                                if !this.can_change_site_source(window,cx) { return; }
                                let site=this.site_state();
                                if site.selected_dirty(cx) || site.file.as_deref()!=Some(key_editor.as_str())
                                    || !site.source_page_current(&key_owner,&key_page)
                                    || !site.source_page.as_ref().is_some_and(|p|p.visible_asset(&key_path,bytes)) { return; }
                                this.site_state_mut().asset_details=None;
                                this.start_site(json!({"operation":"assetDetails","id":key_owner.id,"revision":key_owner.revision,
                                    "draftHash":key_owner.draft_hash,"file":key_editor,"path":key_path,"asset":{"pageId":key_page,"bytes":bytes}}),
                                    Purpose::AssetDetails {owner:key_owner.clone(),editor:key_editor.clone(),page_id:key_page.clone(),path:key_path.clone(),bytes});
                                cx.notify();
                            })));
                        if let Some(detail)=state.asset_details.as_ref().filter(|d| d.id==owner.id && d.revision==owner.revision
                            && d.draft_hash==owner.draft_hash && d.file==editor && d.page_id==page_id && d.path==path && d.bytes==bytes
                            && !state.selected_dirty(cx) && !state.unknown) {
                            let dimensions=detail.width.zip(detail.height).map(|(w,h)|format!("{w} × {h} pixels")).unwrap_or_else(||"Dimensions unavailable".into());
                            let description=format!("{} · {} bytes · {} · SHA-256 {}", detail.format.as_deref().unwrap_or("Other asset"), bytes, dimensions, detail.sha256);
                            browser=browser.child(div().id(SharedString::from(format!("ordinary.sites.asset.{index}.details.summary")))
                                .role(Role::Label).aria_value(description.clone()).child(description))
                                .child("Details describe saved bytes.");
                            if detail.format.is_some() && matches!(editor.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref(), Some("html" | "htm")) {
                                browser = browser.child("Embedded image metadata remains in the file. A copied relative snippet assumes this HTML page has no base URL; add appropriate alternative text.");
                            }
                            let font = asset_font_snippet(&editor, &path);
                            if font.is_some() {
                                browser = browser.child("Check embedding rights before publishing. Rename SiteFont if it conflicts with another family and choose a fallback.");
                            }
                            let image = (detail.format.is_some() && editor.rsplit_once('.').is_some_and(|(_, ext)| {
                                ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
                            })).then(|| asset_image_snippet(&editor, &path));
                            for (suffix, label, text, message) in [
                                ("path", "Copy public asset path", Some(path.clone()), "Copied the public asset path."),
                                ("snippet", "Copy relative HTML image snippet", image,
                                 "Copied HTML snippet. Add appropriate alternative text before using it."),
                                ("font", "Copy relative CSS @font-face", font,
                                 "Copied CSS. Check embedding rights, family name and fallback before publishing."),
                            ] {
                                let Some(text) = text else { continue };
                                let owner=owner.clone();let page_id=page_id.clone();let path=path.clone();let editor=editor.clone();let sha=detail.sha256.clone();
                                browser=browser.child(Button::new(SharedString::from(format!("ordinary.sites.asset.{index}.copy-{suffix}")))
                                    .label(label).on_activate(disabled,cx.listener(move |this,_,window,cx| {
                                        if !this.can_change_site_source(window,cx) { return; }
                                        let site=this.site_state_mut();
                                        if site.selected_dirty(cx) || site.unknown || site.file.as_deref()!=Some(editor.as_str())
                                            || !site.source_page_current(&owner,&page_id)
                                            || !site.source_page.as_ref().is_some_and(|p|p.visible_asset(&path,bytes))
                                            || !site.asset_details.as_ref().is_some_and(|d|d.id==owner.id && d.revision==owner.revision
                                                && d.draft_hash==owner.draft_hash && d.file==editor && d.page_id==page_id && d.path==path && d.sha256==sha) { return; }
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                                        site.message = message.into();
                                        cx.notify();
                                    })));
                            }
                        }
                    }
                    browser = browser.child(source_form::asset_controls(self, page, index, blocked, cx));
                }
            }
            for (id,label,next) in [
                ("ordinary.sites.assets.previous","Previous assets",page.asset_start.checked_sub(SOURCE_PAGE)),
                ("ordinary.sites.assets.next","More assets",(end < rows.len()).then_some(end)),
            ] {
                let Some(offset) = next else { continue; };
                let page_id = page.page_id.clone(); let owner = owner.clone();
                let query=page.asset_query.clone();let kind=page.asset_kind;let old_offset=page.asset_start;
                browser = browser.child(Button::new(id).label(label).on_activate(blocked,
                    cx.listener(move |this,_,window,cx| {
                        if !this.can_change_site_source(window,cx) { return; }
                        let site=this.site_state_mut();
                        if !site.source_page_current(&owner,&page_id) { return; }
                        if let Some(page) = &mut site.source_page {
                            if page.asset_query==query && page.asset_kind==kind && page.asset_start==old_offset && offset < page.visible_assets().count() {
                                page.asset_start = offset;
                                site.asset_details=None;
                                cx.notify();
                            }
                        }
                    })));
            }
        }
        for (id, label, offset) in [
            ("ordinary.sites.files.previous", "Previous files", page.offset.checked_sub(SOURCE_PAGE)),
            ("ordinary.sites.files.next", "More files", (page.offset + SOURCE_PAGE < page.total).then_some(page.offset + SOURCE_PAGE)),
        ] {
            if let Some(offset) = offset {
                let owner = owner.clone();
                let page_id = page.page_id.clone();
                browser = browser.child(Button::new(id).label(label).on_activate(blocked, cx.listener(move |this, _, window, cx| {
                        if this.can_change_site_source(window, cx) && this.site_state().source_page_current(&owner, &page_id) {
                            this.load_site_files(owner.clone(), offset);
                            cx.notify();
                        }
                    })));
            }
        }
        browser
    }

}
impl<T: SitesScreen> SitesActions for T {}

pub(crate) trait SitesControls: SitesScreen {
    fn revisit_site(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_change_site_source(w, cx) { return false; }
        let state = self.site_state();
        if !state.can_revisit_site(id) { return false; }
        if state.selected.as_ref().is_some_and(|item| item.id == id) { return true; }
        let Some(revision) = state.revision.clone().flatten() else { return false; };
        let Some(item) = state.items.iter().find(|item| item.id == id) else { return false; };
        let owner = SourceOwner { id: item.id.clone(), draft_hash: item.draft_hash.clone(), revision };
        self.open_saved_site(owner, None);
        true
    }
    fn site_create_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = self.site_state();
        let mut create = div().flex().flex_col().min_w_0().w_full().gap_3()
            .rounded(px(18.)).p_4().border_1().border_color(cx.theme().border)
            .bg(cx.theme().muted.opacity(0.35))
            .child(div().id("ordinary.sites.create.heading").role(Role::Heading)
                .text_lg().font_weight(FontWeight::SEMIBOLD).child("Create a site"));
        let accent = if cx.theme().is_dark() { rgb(0x75b3ff) } else { rgb(0x075bcd) };
        let title_input = state.title.read(cx).value();
        let draft = site_label(title_input.as_ref());
        let description_input = state.description.read(cx).value();
        let length = site_label(description_input.as_ref()).encode_utf16().count();
        let title_length = draft.encode_utf16().count();
        let mut name = div().flex().items_center().gap_2()
            .child(div().min_w_0().flex_1()
                .child(Input::new(&state.title).aria_label("New site title").disabled(busy)));
        if title_length > 130 {
            name = name.child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child(format!("{title_length}/160")));
        }
        if state.local_editor && description_input.is_empty() {
            name = name.child(Button::new("ordinary.sites.description.toggle").ghost()
                .label(if state.show_description {"Hide description"} else {"+ Description"})
                .on_activate(busy,cx.listener(|this,_,w,cx| {
                    if this.site_actions_blocked() || this.site_state().busy() ||
                        this.site_state().composing(w,cx) || !this.site_state().description.read(cx).value().is_empty() {return;}
                    let state = this.site_state_mut();
                    state.show_description = !state.show_description;
                    if state.show_description {state.description.read(cx).focus_handle(cx).focus(w,cx);}
                    cx.notify();
                })));
        }
        create = create.child(name);
        if state.local_editor && (state.show_description || !description_input.is_empty()) {
            create = create.child(Textarea::new(&state.description)
                .aria_label("New site description").disabled(busy));
            if length > 900 {
                create = create.child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(format!("{length}/2,000 · The first 1,000 characters appear on the page.")));
            }
        }
        let mut gallery = div().flex().flex_wrap().gap_3().w_full();
        for (template, title, description) in [
            ("landing", "Landing page", "Intro and two highlights"),
            ("portfolio", "Portfolio", "Projects and an about section"),
            ("blank", "Blank canvas", "Title and description only"),
        ] {
            let selected = state.template == template;
            let card = div().w_full().min_w_0().flex().flex_col().gap_2()
                .child(starters::preview(template, draft, cx))
                .child(div().flex().items_center().justify_between().w_full()
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().foreground).child(title))
                    .when(selected, |row| row.child(div().size(px(18.)).rounded_full()
                        .bg(rgb(0x0866eb)).text_color(rgb(0xffffff)).text_sm()
                        .flex().items_center().justify_center().child("✓"))));
            gallery = gallery.child(Button::new(SharedString::from(format!("ordinary.sites.template.{template}")))
                .ghost().flex_basis(px(190.)).flex_grow_1().flex_shrink_1().min_w(px(170.))
                .h(px(170.)).p_2().rounded(px(14.)).border_1()
                .border_color(if selected { accent.into() } else { cx.theme().border })
                .bg(cx.theme().background).selected(selected).tooltip(description)
                .accessibility_label(format!("{title}{} · {description}", if selected { " · selected" } else { "" }))
                .child(card).on_activate(busy || state.revision.is_none(), cx.listener(move |this, _, _, cx| {
                    if this.site_state().template == template { return; }
                    this.site_state_mut().template = template;
                    cx.notify();
                })));
        }
        create = create.child(gallery);
        let mut form = div().flex().flex_col().min_w_0().w_full();
        if let Some(revision) = state.revision.clone() {
            form = form.child(div().flex().items_center().gap_3().flex_wrap().child(
                Button::new("ordinary.sites.create")
                    .primary()
                    .bg(rgb(0x0866eb)).text_color(rgb(0xffffff))
                    .label("Create local site").h(px(36.)).rounded(px(10.)).px_4()
                    .on_activate(busy || draft.is_empty() || title_length > 160 || length > 2000 || state.selected.is_some()
                            && state.source_edited(cx)
                            || !state.version_label.read(cx).value().is_empty()
                            || state.metadata_dirty(cx), cx.listener(move |this, _, window, cx| {
                        if this.site_state().composing(window, cx) {
                            this.site_state_mut().message = "Finish composing first.".into();
                            return;
                        }
                        let title = site_label(this.site_state().title.read(cx).value().as_ref()).to_owned();
                        let description = site_label(this.site_state().description.read(cx).value().as_ref()).to_owned();
                        let template = this.site_state().template;
                        if title.is_empty() || title.encode_utf16().count() > 160
                            || description.encode_utf16().count() > 2000 {
                            this.site_state_mut().message = "Enter a title of up to 160 characters and a description of up to 2,000.".into();
                            cx.notify();
                            return;
                        }
                        let mut request = json!({"operation":"create","revision":revision,"title":title,"template":template});
                        if this.site_state().local_editor { request["description"] = json!(description); }
                        this.start_site(request,Purpose::Create);
                        cx.notify();
                    })),
            ).child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Private until you publish.")));
        }
        create.child(form)
    }
    fn sites_controls(
        &mut self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let state = self.site_state();
        if let Some(form) = &state.source_form {
            return source_form::panel(self, panel, form, cx);
        }
        let editing_blocked = self.site_actions_blocked() || state.busy();
        let busy = editing_blocked || state.unknown;
        if state.selected.is_none() {
            panel = panel.child(self.site_create_controls(busy, cx));
        }
        let heading = div().id("ordinary.sites.heading").role(Role::Heading)
            .aria_label("Local Sites").child("Local Sites");
        let resize = Button::new("ordinary.sites.expand")
            .label(if state.expanded { "Show chat alongside Sites" } else { "Expand Sites workspace" })
            .on_activate(false, cx.listener(|this, _, _, cx| {
                this.site_state_mut().expanded = !this.site_state().expanded;
                cx.notify();
            }));
        let heading = div().flex().items_center().justify_between().child(heading
            .text_lg().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground));
        if self.has_full_sites() {
            panel = panel.child(heading.child(resize));
        }
        let mut sources = div().flex().flex_wrap().items_center().gap_2();
        if !self.has_full_sites() {
            sources = sources.w_full().pt_3().border_t_1().border_color(cx.theme().border)
                .child(div().id("ordinary.sites.library.heading").role(Role::Heading)
                    .flex_grow_1().text_lg().font_weight(FontWeight::SEMIBOLD).child("Your sites"));
        }
        sources = sources.child(
                Button::new("ordinary.sites.load")
                    .ghost().icon(gpui_kit::assets::IconName::RefreshCw)
                    .tooltip(if state.revision.is_some() {"Refresh sites"} else {"Load local sites"})
                    .accessibility_label(if state.revision.is_some() {"Refresh sites"} else {"Load local sites"})
                    .on_activate(busy || state.dirty(cx), cx.listener(|this, _, window, cx| {
                        if this.can_change_site_source(window, cx) {
                            this.start_site(json!({"operation":"list"}), Purpose::List);
                            cx.notify();
                        }
                    })),
            );
        if !self.has_full_sites() {
            let blocked=busy || state.revision.is_none() || state.selected_dirty(cx) || self.preview_active();
            sources=sources.child(work_source::button(blocked,cx).outline());
            sources=sources.child(Button::new("ordinary.sites.import-folder").outline().label("Import site folder")
                .on_activate(blocked,cx.listener(|this,_,window,cx|this.choose_site_folder(false,window,cx))));
            if let Some(selected)=state.source_owner(){
                let confirmed=state.confirm_replace.as_ref()==Some(&selected);
                sources=sources.child(Button::new("ordinary.sites.replace-folder").ghost()
                    .label(if confirmed {"Confirm replacement and choose folder"}else{"Replace draft files"})
                    .on_activate(blocked,cx.listener(|this,_,window,cx|this.choose_site_folder(true,window,cx))));
            }
            panel=panel.child(sources);
            panel=work_source::controls(self,panel,blocked,cx);
            if let Some(selected)=state.source_owner(){
                let confirmed=state.confirm_replace.as_ref()==Some(&selected);
                if confirmed{
                    panel=panel.child(div().child("The chosen folder will replace all draft files. Saved versions will stay available."))
                        .child(Button::new("ordinary.sites.cancel-replace").label("Keep current draft")
                        .on_activate(blocked,cx.listener(|this,_,_,cx|{this.site_state_mut().confirm_replace=None;cx.notify();})));
                }
            }
        } else {
            panel=panel.child(sources);
        }
        if !self.has_full_sites() && state.items.is_empty() && !state.unknown {
            let hint = if state.busy() { "Opening your sites…" }
                else if state.revision.is_none() { "Load your local sites to get started." }
                else { "Your saved sites will appear here." };
            panel = panel.child(div().id("ordinary.sites.library.empty").role(Role::Status)
                .text_sm().text_color(cx.theme().muted_foreground).child(hint));
        }
        if let Some(Some(revision)) = state.revision.clone().filter(|_| !state.items.is_empty()) {
            let query = state.search.read(cx).value().to_string();
            let needle = query.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}').to_lowercase();
            panel = panel.child(Input::new(&state.search).aria_label("Search sites"));
            if state.local_editor {
                let mut filters = div().flex().flex_wrap().gap_2();
                for (id,label,filter) in [
                    ("ordinary.sites.all","All sites",ShelfFilter::All),
                    ("ordinary.sites.drafts","Drafts",ShelfFilter::Drafts),
                    ("ordinary.sites.live","Live",ShelfFilter::Live),
                ] {
                    let count = state.items.iter().filter(|item|filter.includes(item)).count();
                    filters = filters.child(Button::new(id).label(format!("{label} ({count})"))
                        .on_activate(busy || state.shelf_filter==filter,cx.listener(move |this,_,_,cx| {
                            this.site_state_mut().shelf_filter = filter;
                            cx.notify();
                        })));
                }
                panel = panel.child(filters);
            }
            if !query.is_empty() {
                panel = panel.child(Button::new("ordinary.sites.clear-search").label("Clear site search")
                    .on_activate(false, cx.listener(|this, _, window, cx| {
                        this.site_state().search.update(cx, |input, cx| input.set_value("", window, cx));
                        cx.notify();
                    })));
            }
            let mut matches = state.items.iter().filter(|item| {
                state.shelf_filter.includes(item)
                    && (needle.is_empty() || format!("{} {}", item.title, item.description).to_lowercase().contains(&needle))
            }).peekable();
            if (!needle.is_empty() || state.shelf_filter != ShelfFilter::All) && matches.peek().is_none() {
                panel = panel.child(div().id("ordinary.sites.no-results").role(Role::Status).child("No sites match your search."));
            }
            for item in matches {
                let owner = SourceOwner { id: item.id.clone(), draft_hash: item.draft_hash.clone(), revision: revision.clone() };
                if let Some(status) = item.saved_status.filter(|_|state.local_editor) {
                    let selected = state.selected.as_ref().is_some_and(|s|s.id==item.id);
                    let summary = format!("{} · {}{}", item.title, status.label(), if selected { " · selected" } else { "" });
                    panel = panel.child(div().id(SharedString::from(format!("ordinary.sites.state.{}", owner.id)))
                        .role(Role::Label).aria_value(summary).child(status.label()));
                }
                panel = panel.child(
                    Button::new(SharedString::from(format!("ordinary.sites.item.{}", owner.id)))
                        .label(item.title.clone())
                        .on_activate(busy || state.switch_blocked(cx), cx.listener(move |this, _, window, cx| {
                            if this.can_change_site_source(window, cx) && this.site_state().listed_source_current(&owner) {
                                this.open_saved_site(owner.clone(), None);
                                cx.notify();
                            }
                        })),
                );
        }
        if let (Some(item), Some(Some(revision))) =
            (state.selected.clone(), state.revision.clone())
        {
            let id = item.id.clone();
            let hash = item.draft_hash.clone();
            let file_owner = SourceOwner { id: id.clone(), revision: revision.clone(), draft_hash: hash.clone() };
            let file_blocked = busy || state.switch_blocked(cx) || self.preview_active();
            panel = panel.child(self.saved_site_files(&file_owner, file_blocked, cx));
            if state.has_styles {
                let (next, label) = if matches!(state.file.as_deref(), None | Some("index.html")) {
                    ("styles.css", "Edit stylesheet")
                } else {
                    ("index.html", "Edit HTML page")
                };
                let owner = file_owner.clone();
                panel = panel.child(
                    Button::new("ordinary.sites.switch-file")
                        .label(label)
                        .on_activate(file_blocked, cx.listener(move |this, _, window, cx| {
                            if this.can_change_site_source(window, cx) && this.site_state().source_owner().as_ref() == Some(&owner) {
                                let file = (next != "index.html").then_some(next);
                                this.open_saved_site(owner.clone(), file);
                                cx.notify();
                            }
                        })),
                );
            }
            if state.local_editor {
                panel=panel.child(self.local_file_controls(busy,cx));
            }else if let Some(file) = state.file.clone() {
                let display = visible_source_path(&file);
                let source_label = match file.as_str() {
                    "index.html" => "Site HTML source".into(),
                    "styles.css" => "Site CSS source".into(),
                    _ => format!("Site source {display}"),
                };
                panel = panel.child(format!("{} · {display}", item.title))
                    .child(Textarea::new(&state.text).aria_label(source_label).disabled(editing_blocked))
                    .child(Button::new("ordinary.sites.save").label("Save local source")
                        .on_activate(busy || self.preview_active() || state.metadata_dirty(cx) || state.text.read(cx).value().as_ref()==state.saved, cx.listener(move |this, _, window, cx| {
                            if this.site_actions_blocked() || this.preview_active()
                                || this.site_state().composing(window, cx) || this.site_state().metadata_dirty(cx)
                                || this.site_state().source_owner().as_ref() != Some(&file_owner)
                                || this.site_state().file.as_deref() != Some(file.as_str()) {
                                return;
                            }
                            let text = this.site_state().text.read(cx).value().to_string();
                            if !valid_source_text(&text) {
                                this.site_state_mut().message = "Use valid source text up to 64 KiB without unsupported control characters.".into();
                                cx.notify();
                                return;
                            }
                            this.start_site(json!({"operation":"save","revision":file_owner.revision,"id":file_owner.id,"draftHash":file_owner.draft_hash,"file":file,"text":text}),
                                Purpose::Save);
                            cx.notify();
                        })));
            }
            let metadata_id = id.clone();
            let metadata_hash = hash.clone();
            let metadata_revision = revision.clone();
            panel = panel.child(div().id("ordinary.sites.settings.heading").role(Role::Heading).child("Site settings"))
                .child(Input::new(&state.metadata_title).aria_label("Site title").disabled(editing_blocked))
                .when(state.saved_slug.is_some(), |panel|panel.child(Input::new(&state.metadata_slug).aria_label("Local site address").disabled(editing_blocked)))
                .child(Textarea::new(&state.metadata_description).aria_label("Site description").disabled(editing_blocked))
                .child(Button::new("ordinary.sites.metadata.save").label("Save site settings")
                    .on_activate(busy || self.preview_active() || !state.metadata_dirty(cx) || state.source_edited(cx) || !state.title.read(cx).value().is_empty() || !state.version_label.read(cx).value().is_empty(), cx.listener(move |this,_,window,cx| {
                        if this.preview_active() || this.site_state().composing(window,cx) || this.site_state().source_edited(cx) { return; }
                        let title=this.site_state().metadata_title.read(cx).value().to_string();
                        let description=this.site_state().metadata_description.read(cx).value().to_string();
                        let slug = this.site_state().saved_slug.as_ref().and_then(|saved| {
                            let value = this.site_state().metadata_slug.read(cx).value().to_string();
                            (value != *saved).then_some(value)
                        });
                        if !crate::ordinary_code_actor::valid_site_metadata(&title,&description,slug.as_deref()) {
                            this.site_state_mut().message=if slug.is_some() && !crate::ordinary_code_actor::valid_site_metadata("Site","",slug.as_deref()) {
                                "Use 3–63 lowercase letters, numbers or hyphens for the site address. Start and end with a letter or number."
                            } else {"Enter a title and description within the limits, without surrounding spaces."}.into();return;
                        }
                        let mut params=json!({"operation":"updateMetadata","revision":metadata_revision,"id":metadata_id,"draftHash":metadata_hash,"title":title,"description":description});
                        if let Some(slug)=&slug {params["slug"]=json!(slug);}
                        this.start_site(params,Purpose::Metadata{id:metadata_id.clone(),hash:metadata_hash.clone(),title,description,slug});cx.notify();
                    })));
            let preview_owner=(id.clone(),revision.clone(),hash.clone());
            panel=panel.child(Button::new("ordinary.sites.preview").label("Preview saved site")
                .on_activate(busy||state.selected_dirty(cx)||self.preview_active(), cx.listener(move|this,_,window,cx|{
                    if this.site_actions_blocked()||this.site_state().composing(window,cx)||this.site_state().preview_owner(cx).as_ref()!=Some(&preview_owner){this.site_state_mut().message="Save changes and select a site before previewing.".into();}
                    else if !this.open_site_preview(preview_owner.clone()){this.site_state_mut().message="Saved site preview is unavailable.".into();}
                    cx.notify();
                })));
            }
        }
        if let (Some(item), Some(Some(revision))) =
            (state.selected.clone(), state.revision.clone())
        {
            let source_dirty = state.selected_unsaved(cx)>0 || state.metadata_dirty(cx);
            let id = item.id.clone();
            let hash = item.draft_hash.clone();
            let rev = revision.clone();
            panel=panel.child(div().id("ordinary.sites.versions.heading").role(Role::Heading).aria_label("Local saved versions").child("Local saved versions"))
                .child(if state.local_editor{"Compare all files, read a saved source file, or restore a version to the local draft."}else{"Versions capture the saved bundle. Read HTML, CSS or the selected source file up to 64 KiB."})
                .child(Button::new("ordinary.sites.versions.load").label("Show saved versions").on_activate(busy, cx.listener(move|this,_,window,cx|{if this.site_state().composing(window,cx){return;}this.start_site(json!({"operation":"versions","revision":rev,"id":id,"draftHash":hash}),Purpose::Versions{from_preview:false,id:id.clone(),revision:rev.clone(),hash:hash.clone()});cx.notify();})))
                .child(Input::new(&state.version_label).aria_label("Version name").disabled(busy));
            if let Some((version_revision, versions)) = &state.versions {
                if *version_revision == revision {
                    let query = if state.local_editor { state.version_filter.read(cx).value().to_string() } else { String::new() };
                    let visible = |version: &Version| version_matches(version,&query)
                        || state.retirement.as_ref().is_some_and(|review|review.includes(version))
                        || state.history_compare.as_ref().is_some_and(|review|review.includes(version));
                    if state.local_editor {
                        let shown = versions.iter().filter(|version| visible(version)).count();
                        let owner = (item.id.clone(), revision.clone(), item.draft_hash.clone());
                        let blocked_filter = busy || state.retirement.is_some();
                        panel = panel.child(Input::new(&state.version_filter).aria_label("Filter saved versions by label or number").disabled(blocked_filter))
                            .child(format!("{} of 30 saved version slots in use · {shown} shown",versions.len()));
                        if !query.is_empty() {
                            let expected = owner.clone();
                            panel = panel.child(Button::new("ordinary.sites.versions.filter.clear").label("Clear version filter")
                                .on_activate(blocked_filter,cx.listener(move |this,_,w,cx| {
                                    let site = this.site_state_mut();
                                    if site.source_owner().is_none_or(|o| (o.id,o.revision,o.draft_hash) != expected)
                                        || site.busy() || site.retirement.is_some() || site.composing(w,cx) { return; }
                                    site.version_filter.update(cx, |field,cx| field.set_value("",w,cx));
                                    cx.notify();
                                })));
                        }
                        if let Some(current) = versions.iter().find(|row| row.hash == item.draft_hash) {
                            let current = current.clone();
                            let revealed = shown == 1 && version_matches(&current,&query);
                            let expected = owner.clone();
                            panel = panel.child(Button::new("ordinary.sites.versions.filter.reveal-current")
                                .label(format!("Reveal current draft version {}",current.number))
                                .on_activate(blocked_filter || revealed,cx.listener(move |this,_,w,cx| {
                                    let site = this.site_state_mut();
                                    if site.source_owner().is_none_or(|o| (o.id,o.revision,o.draft_hash) != expected)
                                        || site.busy() || site.retirement.is_some() || site.composing(w,cx)
                                        || !site.versions.as_ref().is_some_and(|(r,rows)| r == &expected.1 && rows.contains(&current)) { return; }
                                    site.version_filter.update(cx, |field,cx| field.set_value(format!("v{}",current.number),w,cx));
                                    cx.notify();
                                })));
                        } else {
                            panel = panel.child("No retained version matches the current saved draft.");
                        }
                        if shown == 0 && !versions.is_empty() { panel = panel.child("No saved versions match this filter."); }
                        panel = history_compare::panel(self,panel,busy,cx);
                    }
                    for (index, version) in versions.iter().enumerate().filter(|(_,version)| visible(version)) {
                        let label = format!(
                            "Version {} · {} · {} · {} files · {} bytes · {}",
                            version.number,
                            version.label.as_deref().unwrap_or("Unnamed"),
                            version.created_at.as_deref().unwrap_or("Date unavailable"),
                            version
                                .file_count
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| "?".into()),
                            version
                                .bytes
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| "?".into()),
                            version.status.as_deref().unwrap_or("status unavailable")
                        );
                        panel = panel.child(
                            div()
                                .id(SharedString::from(format!(
                                    "ordinary.sites.version.{index}"
                                )))
                                .role(Role::Group)
                                .aria_label(label.clone())
                                .child(label),
                        );
                        if state.local_editor {
                            panel = history_compare::controls(self, panel, index, version, busy, cx);
                        }
                        if state.local_editor && state.history_compare.is_none() {
                            panel = comparison::version_controls(self, panel, index, version, busy, cx);
                            panel = retirement::controls(self, panel, index, version, busy, cx);
                            let selected = version.clone();
                            let owner = (item.id.clone(), revision.clone(), item.draft_hash.clone());
                            panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.version.{index}.prepare")))
                                .label(format!("Prepare publication for version {}", version.number))
                                .on_activate(busy || state.retirement.is_some() || self.preview_active(), cx.listener(move |this, _, w, cx| {
                                    let site = this.site_state();
                                    if this.site_actions_blocked() || this.preview_active() || site.busy() || site.history_compare.is_some()
                                        || site.launch_selection().as_ref() != Some(&owner)
                                        || !site.versions.as_ref().is_some_and(|(r, rows)|
                                            r == &owner.1 && rows.get(index) == Some(&selected)) { return; }
                                    this.prepare_site_version(selected.clone(), w, cx);
                                })));
                        }
                        if state.history_compare.is_some() { continue; }
                        let mut files = vec![("index.html", "HTML".to_owned(), "HTML"), ("styles.css", "CSS".to_owned(), "CSS")];
                        if let Some(file) = state.file.as_deref().filter(|f| !matches!(*f, "index.html" | "styles.css")) {
                            files.push((file, visible_source_path(file), "current"));
                        }
                        for (file, kind, key) in files {
                            let file = file.to_owned();
                            let id = item.id.clone();
                            let hash = item.draft_hash.clone();
                            let rev = revision.clone();
                            let version_id = version.id.clone();
                            let version_hash = version.hash.clone();
                            let number = version.number;
                            panel=panel.child(Button::new(SharedString::from(format!("ordinary.sites.version.{index}.{key}"))).label(format!("Read version {number} {kind}")).on_activate(busy, cx.listener(move|this,_,window,cx|{if this.site_state().composing(window,cx){return;}this.start_site(json!({"operation":"versionRead","revision":rev,"id":id,"draftHash":hash,"versionId":version_id,"versionHash":version_hash,"file":file}),Purpose::VersionRead{id:id.clone(),revision:rev.clone(),hash:hash.clone(),version_id:version_id.clone(),version_hash:version_hash.clone(),number,file:file.clone()});cx.notify();})));
                        }
                    }
                    let previous = versions.clone();
                    let expected = previous.first().map(|v| v.id.clone());
                    let id = item.id.clone();
                    let hash = item.draft_hash.clone();
                    let rev = revision.clone();
                    let unnamed = site_label(state.version_label.read(cx).value().as_ref()).is_empty();
                    let next_number = next_version_number(&previous);
                    let version_action = if unnamed && state.local_editor {
                        next_number.map(|n|format!("Save as Version {n}")).unwrap_or_else(|| "Version numbering exhausted".into())
                    } else {
                        "Save named local version".to_string()
                    };
                    let same = previous.first().is_some_and(|v| v.hash == hash);
                    panel = panel.child(Button::new("ordinary.sites.versions.save")
                        .label(version_action)
                        .on_activate(busy || state.history_compare.is_some() || source_dirty || previous.len() >= 30 || same || state.local_editor && next_number.is_none()
                            || (!state.local_editor && unnamed), cx.listener(move |this, _, window, cx| {
                            let site = this.site_state();
                            if site.composing(window,cx) || site.selected_unsaved(cx)>0 || site.history_compare.is_some()
                                || site.metadata_dirty(cx)
                                || !site.versions.as_ref().is_some_and(|(r,rows)| *r == rev && rows == &previous) {
                                return;
                            }
                            let mut label = site_label(site.version_label.read(cx).value().as_ref()).to_owned();
                            if site.local_editor && label.is_empty() {
                                let Some(number) = next_version_number(&previous) else { return; };
                                label = format!("Version {number}");
                            }
                            this.start_site(json!({"operation":"saveVersion","revision":rev,"id":id,
                                "draftHash":hash,"label":label,"expectedLatest":expected}),
                                Purpose::VersionSave{id:id.clone(),hash:hash.clone(),label,previous:previous.clone()});
                            cx.notify();
                        })));
                    if same {
                        panel = panel.child("The newest saved version already matches these files.");
                    } else if versions.len() >= 30 {
                        panel = panel.child("This site has reached the limit of 30 saved versions.");
                    }
                }
            }
        }
        if let Some(compared) = &state.comparison {
            panel = comparison::panel(self, panel, compared, busy, cx);
        }
        if let Some(viewer) = &state.version_viewer {
            let heading = format!("Version {} · {} · read-only", viewer.number, visible_source_path(&viewer.file));
            panel = panel.child(
                div()
                    .id("ordinary.sites.version.reader.heading")
                    .role(Role::Heading)
                    .aria_label(heading.clone())
                    .child(heading),
            );
            if viewer.source.is_none() {
                panel = panel.child("This file is not present in this saved version.");
            } else {
                let pages = viewer.chunks.len().div_ceil(4).max(1);
                for (index, chunk) in viewer
                    .chunks
                    .iter()
                    .enumerate()
                    .skip(viewer.page * 4)
                    .take(4)
                {
                    let label = format!("Part {} of {}\n{}", index + 1, viewer.chunks.len(), chunk);
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!(
                                "ordinary.sites.version.reader.{index}"
                            )))
                            .role(Role::Group)
                            .aria_label(label.clone())
                            .child(label),
                    );
                }
                if pages > 1 {
                    panel = panel
                        .child(format!("Page {} of {pages}", viewer.page + 1))
                        .child(
                            Button::new("ordinary.sites.version.previous")
                                .label("Previous version page")
                                .on_activate(busy || viewer.page == 0, cx.listener(|this, _, _, cx| {
                                    if let Some(v) = this.site_state_mut().version_viewer.as_mut() {
                                        v.page = v.page.saturating_sub(1);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("ordinary.sites.version.next")
                                .label("Next version page")
                                .on_activate(busy || viewer.page + 1 >= pages, cx.listener(|this, _, _, cx| {
                                    if let Some(v) = this.site_state_mut().version_viewer.as_mut() {
                                        v.page =
                                            (v.page + 1).min(v.chunks.len().saturating_sub(1) / 4);
                                    }
                                    cx.notify();
                                })),
                        );
                }
            }
            if state.draft_source_from_version().is_some() {
                panel = panel.child(
                    Button::new("ordinary.sites.version.use-in-draft")
                        .label("Copy version into draft editor")
                        .on_activate(busy || state.selected_dirty(cx), cx.listener(|this, _, window, cx| {
                            if this.site_actions_blocked() || this.site_state().busy()
                                || this.site_state().unknown || this.site_state().selected_dirty(cx)
                                || this.site_state().composing(window, cx) {
                                return;
                            }
                            if let Some(source) = this.site_state().draft_source_from_version().map(str::to_owned) {
                                let source=if this.site_state().local_editor{
                                    let Some(page)=this.site_state_mut().buffers.replace_text(source) else{return;};page
                                }else{source};
                                this.site_state().text.update(cx, |field, cx| field.set_value(source, window, cx));
                                this.site_state_mut().version_viewer = None;
                                this.site_state_mut().message = "Version copied into the editor. Save the draft to keep this change.".into();
                                cx.notify();
                            }
                        })),
                );
            }
            panel = panel.child(
                Button::new("ordinary.sites.version.close")
                    .label("Close version reader")
                    .on_activate(busy, cx.listener(|this, _, _, cx| {
                        this.site_state_mut().version_viewer = None;
                        cx.notify();
                    })),
            );
        }
        if state.selected.is_some() {
            panel = panel.child(self.site_create_controls(busy, cx));
        }
        if state.local_editor && state.buffers.other_dirty()>0 {
            panel=panel.child(self.parked_file_controls(busy,cx));
        }
        // Native source edits have their own reviewed discard-and-reload
        // action. Clearing a version name or site details must not bypass it.
        let clear_source = !state.local_editor || state.unknown;
        if clear_source && state.source_edited(cx) || state.other_edits(cx) {
            panel = panel.child(
                Button::new("ordinary.sites.discard")
                    .label(if !clear_source { "Clear unsaved site details and version name" }
                        else if state.buffers.other_dirty()>0{"Discard current Sites edits"}else{"Discard Sites edits"})
                    .on_activate(editing_blocked, cx.listener(move |this, _, window, cx| {
                        if this.site_actions_blocked() || this.site_state().busy() { return; }
                        if this.site_state().composing(window, cx) {
                            this.site_state_mut().message = "Finish composing first.".into();
                            return;
                        }
                        if clear_source && (!this.site_state().local_editor || this.site_state().unknown) {
                            let saved = if this.site_state().local_editor{
                                this.site_state_mut().buffers.discard_current().unwrap_or_default()
                            }else{this.site_state().saved.clone()};
                            this.site_state_mut().saved=saved.clone();
                            this.site_state_mut().source_search.clear(window, cx);
                            this.site_state()
                                .text
                                .update(cx, |v, cx| v.set_value(saved, window, cx));
                        }
                        this.site_state()
                            .title
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                        this.site_state()
                            .description
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                        this.site_state()
                            .version_label
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                        if let Some(item) = this.site_state().selected.as_ref() {
                            let title=item.title.clone();let description=item.description.clone();
                            let slug=this.site_state().saved_slug.clone().unwrap_or_default();
                            this.site_state().metadata_slug.update(cx,|v,cx|v.set_value(slug,window,cx));
                            this.site_state().metadata_title.update(cx, |v, cx| v.set_value(title, window, cx));
                            this.site_state().metadata_description.update(cx, |v, cx| v.set_value(description, window, cx));
                        }
                        cx.notify();
                    })),
            );
        }
        if !state.message.is_empty() && (state.selected.is_some() || state.message != "Saved local sites loaded.") {
            panel = panel.child(
                div()
                    .id("ordinary.sites.message")
                    .aria_label(state.message.clone())
                    .role(Role::Status)
                    .child(state.message.clone()),
            );
        }
        panel
    }
}

impl<T: SitesScreen> SitesControls for T {}

#[path="ordinary_sites_file_controls.rs"] mod file_controls;
use file_controls::LocalFileControls;
