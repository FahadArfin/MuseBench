//! Labels and item choices from the last loaded draft.
use crate::ordinary_code_actor::DraftAttachmentKind;
use musebench_core::{ordinary_code_protocol::*, protocol::Revision};

const PER_KIND: usize = 20;
const LABEL_CHARS: usize = 80;

pub(super) fn matches(review: &(Target, String, Revision), loaded: &(Target, String, OrdinaryCodeShelf)) -> bool {
    review.0.project_id == loaded.0.project_id && review.0.task_id == loaded.0.task_id
        && review.1 == loaded.1 && review.2 == loaded.2.draft_revision
}

fn basename(value: &str) -> String {
    let path = if let Some((_, address)) = value.split_once("://") {
        // An authority alone is never a filename. Ignore URL parameters before
        // looking for separators, including any slash in a query or fragment.
        let location = address.split(['?', '#']).next().unwrap_or("");
        location.split_once('/').map_or("", |(_, path)| path)
    } else {
        value
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    if matches!(name,""|"."|"..") || name.contains(':') {return "name unavailable".into();}
    let mut chars=name.chars().filter(|&c|!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}')).map(|c|if c.is_control(){' '}else{c});
    let mut label:String=chars.by_ref().take(LABEL_CHARS).collect();if chars.next().is_some(){label.push('…');}
    if label.trim().is_empty(){"name unavailable".into()}else{label.trim().to_owned()}
}

fn page_site(page: &str) -> String {
    // Display only, never navigation/authorization. Omit credentials, path,
    // query and fragment; unsupported authority forms get an honest fallback.
    let authority=page.strip_prefix("https://").or_else(||page.strip_prefix("http://")).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
    let host=authority.split(':').next().unwrap_or("");
    if authority.contains('@') || host.is_empty() || host.len()>LABEL_CHARS || !host.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'.'|b'-')) {"page site unavailable".into()} else {host.to_owned()}
}

pub(super) struct Row {
    pub label: String,
    pub removal: Option<(DraftAttachmentKind, usize)>,
}

impl Row {
    fn notice(label: String) -> Self {
        Self { label, removal: None }
    }
}

fn list<T>(
    rows: &mut Vec<Row>,
    label: &str,
    kind: DraftAttachmentKind,
    items: &OrdinaryCodeList<T>,
    describe: impl Fn(usize, &T) -> String,
) {
    match items {
        OrdinaryCodeData::Inline(items) => {
            if items.is_empty() {
                rows.push(Row::notice(format!("{label}: none saved.")));
            }
            for (index, item) in items.iter().take(PER_KIND).enumerate() {
                rows.push(Row { label: describe(index+1, item), removal: Some((kind, index)) });
            }
            if items.len() > PER_KIND {
                rows.push(Row::notice(format!("{label}: showing the first {PER_KIND} of {} saved records.", items.len())));
            }
        }
        OrdinaryCodeData::Reference(_) => rows.push(Row::notice(format!(
            "{label}: details unavailable; {}. Existing records stay saved.",
            super::draft_attachment_count(items)
        ))),
    }
}

pub(super) fn rows(draft: Option<&OrdinaryCodeDraft>) -> Vec<Row> {
    let Some(draft)=draft else{return vec![Row::notice("No saved draft attachments.".into())];};
    let mut rows=Vec::new();
    list(&mut rows,"Files",DraftAttachmentKind::File,&draft.files,|index,file|format!("File {index}: {}",basename(&file.path)));
    list(&mut rows,"Images",DraftAttachmentKind::Image,&draft.images,|index,image|{
        let format=match image.mime.as_str(){"image/png"=>"PNG","image/jpeg"=>"JPEG","image/webp"=>"WebP",_=>"format unavailable"};
        let size=if image.bytes<=9_007_199_254_740_991{format!("{} bytes",image.bytes)}else{"size unavailable".into()};
        let annotation=image.annotation.as_ref().map(|annotation|format!("; annotation marks: {}; original: {}",super::draft_attachment_count(&annotation.marks),basename(&annotation.source.name))).unwrap_or_default();
        format!("Image {index}: {} ({format}, {size}{annotation})",basename(&image.name))
    });
    if let Some(annotations)=&draft.annotations {
        list(&mut rows,"Browser annotations",DraftAttachmentKind::Browser,annotations,|index,annotation|{
            let note=match &annotation.note{OrdinaryCodeData::Inline(note) if note.trim().is_empty()=>"no note",OrdinaryCodeData::Inline(_)=>"note attached",OrdinaryCodeData::Reference(_)=>"note details not loaded"};
            format!("Browser annotation {index}: {} · {note}{}",page_site(&annotation.page),if annotation.style_changes.is_some(){" · style record attached"}else{""})
        });
    }else{rows.push(Row::notice("Browser annotations: none saved.".into()));}
    rows
}

// Explicitly selected details remain bound to the exact loaded shelf review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Detail { Image(usize), Browser(usize) }
pub(super) struct DetailReview { pub binding:(Target,String,Revision), pub detail:Detail }
pub(super) fn choices(draft:Option<&OrdinaryCodeDraft>)->Vec<(Detail,String)> {
    let Some(draft)=draft else{return vec![];};let mut choices=vec![];
    if let OrdinaryCodeData::Inline(images)=&draft.images {for (i,image) in images.iter().take(PER_KIND).enumerate(){if image.annotation.is_some(){choices.push((Detail::Image(i),format!("Read image {} saved comments",i+1)));}}}
    if let Some(OrdinaryCodeData::Inline(annotations))=&draft.annotations {for i in 0..annotations.len().min(PER_KIND){choices.push((Detail::Browser(i),format!("Read browser annotation {} saved note",i+1)));}}
    choices
}
fn note_rows(rows:&mut Vec<String>,label:&str,note:&OrdinaryCodeText,max_units:usize){
    let OrdinaryCodeData::Inline(note)=note else{rows.push(format!("{label}: text not loaded. The saved original is retained."));return;};
    if note.encode_utf16().count()>max_units{rows.push(format!("{label}: exceeds this bounded review. The saved original is retained."));return;}
    if note.is_empty(){rows.push(format!("{label}: empty saved text."));return;}
    // Keep Unicode and line endings. Represent control/bidi characters visibly,
    // so a stored comment cannot impersonate or reorder surrounding controls.
    let mut safe=String::new();for c in note.chars(){if (c.is_control()&&!matches!(c,'\n'|'\r'|'\t'))||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}'){safe.push_str(&format!("[U+{:04X}]",c as u32));}else{safe.push(c);}}
    let chars:Vec<char>=safe.chars().collect();let total=chars.len().div_ceil(512);
    for (i,part) in chars.chunks(512).enumerate(){rows.push(format!("{label} · part {} of {total}: {}",i+1,part.iter().collect::<String>()));}
}
pub(super) fn detail_rows(draft:Option<&OrdinaryCodeDraft>,detail:Detail)->Vec<String>{
    let mut rows=vec!["Saved text only. No image, file or page is opened. Control and direction characters are shown as [U+XXXX].".into()];
    let Some(draft)=draft else{return vec!["This saved attachment is unavailable.".into()];};
    match detail {
        Detail::Image(index)=>{
            let OrdinaryCodeData::Inline(images)=&draft.images else{return vec!["Image metadata is not loaded.".into()];};
            let Some(image)=images.get(index).filter(|_|index<PER_KIND)else{return vec!["This image review is unavailable.".into()];};
            rows.push(format!("Image {}: {}",index+1,basename(&image.name)));
            let Some(annotation)=&image.annotation else{return vec!["No saved image annotation.".into()];};
            let OrdinaryCodeData::Inline(marks)=&annotation.marks else{rows.push("Image comments are not loaded. Saved annotation records are retained.".into());return rows;};
            rows.push(format!("{} recorded marks; drawings are not rendered here.",marks.len()));let mut comments=0;
            for (index,mark) in marks.iter().take(40).enumerate(){if mark.kind=="comment"{comments+=1;if let Some(note)=&mark.text{note_rows(&mut rows,&format!("Saved comment {} (mark {})",comments,index+1),note,1000);}else{rows.push(format!("Saved comment {comments}: text unavailable."));}}}
            if comments==0{rows.push("No saved comment text in these marks.".into());}if marks.len()>40{rows.push("Only the first 40 recorded marks are inspected. Remaining marks stay saved.".into());}
        },
        Detail::Browser(index)=>{
            let Some(OrdinaryCodeData::Inline(annotations))=&draft.annotations else{return vec!["Browser annotation metadata is not loaded.".into()];};
            let Some(annotation)=annotations.get(index).filter(|_|index<PER_KIND)else{return vec!["This browser annotation review is unavailable.".into()];};
            rows.push(format!("Browser annotation {}: {}",index+1,page_site(&annotation.page)));
            let tag=&annotation.target.tag;if tag.len()<=40&&tag.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'){rows.push(format!("Recorded element: {tag}"));}
            note_rows(&mut rows,"Saved requested change",&annotation.note,4000);
            if annotation.style_changes.is_some(){rows.push("Saved style changes are attached; style values, selectors and page contents are not shown.".into());}
        },
    }rows
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draft()->OrdinaryCodeDraft {serde_json::from_value(serde_json::json!({
        "text":"keep text","mode":"plan","files":[{"path":"C:\\PRIVATE\\folder\\report.md","hash":"a".repeat(64)}],
        "images":[{"id":"b".repeat(64),"name":"C:\\PRIVATE\\screen.png","mime":"image/png","bytes":101,"annotation":{"source":{"id":"c".repeat(64),"name":"/PRIVATE/original.png","mime":"image/png","bytes":68},"marks":[{"kind":"comment","x":0.4,"y":0.5,"text":"PRIVATE NOTE"}]}}],
        "annotations":[{"id":"PRIVATE ID","page":"https://example.invalid/PRIVATE?token=SECRET#PRIVATE","target":{"selector":"PRIVATE SELECTOR","tag":"div","title":"PRIVATE TITLE","text":"PRIVATE TEXT","rect":{"x":0,"y":0,"width":1,"height":1}},"note":"PRIVATE NOTE","styleChanges":{"color":"PRIVATE COLOR"}}]
    })).unwrap()}
    #[test]
    fn saved_attachment_review_labels_are_bounded_and_omit_paths_contents_and_page_secrets(){
        let draft=draft();let labels=rows(Some(&draft));let joined=labels.iter().map(|row|row.label.as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("File 1: report.md"));assert!(joined.contains("Image 1: screen.png (PNG, 101 bytes; annotation marks: 1; original: original.png)"));assert!(joined.contains("Browser annotation 1: example.invalid · note attached · style record attached"));
        assert_eq!(labels.iter().filter_map(|row| row.removal.map(|(kind,index)| (kind.as_str(), index))).collect::<Vec<_>>(), vec![("file",0),("image",0),("browser",0)]);
        assert!(!joined.contains("PRIVATE"));assert!(!joined.contains("SECRET"));assert!(!joined.contains("https://"));
        assert_eq!(basename("/folder/"),"name unavailable");assert_eq!(page_site("https://name:SECRET@example.invalid/private"),"page site unavailable");
        assert_eq!(basename("C:\\private#section\\report.md"),"report.md");assert_eq!(basename("https://example.invalid/report.png?token=/SECRET/path"),"report.png");
        assert_eq!(basename("https://PRIVATE@example.invalid?path=/SECRET"),"name unavailable");
        assert_eq!(basename(r"C:\fixture\draft#1.md"),"draft#1.md");
        assert!(!basename("a\u{202e}b\n.md").contains('\u{202e}'));assert!(basename(&"x".repeat(10000)).chars().count()<=LABEL_CHARS+1);
        assert_eq!(serde_json::to_value(&draft).unwrap()["text"],"keep text");
    }
    #[test]
    fn saved_attachment_review_keeps_unresolved_records_unavailable_and_bounds_each_list(){
        let mut draft=draft();draft.files=serde_json::from_value(serde_json::json!({"kind":"contentRef","bodyRef":"PRIVATE REF","encoding":"json","bytes":100,"characters":100,"hash":"a".repeat(64),"records":100})).unwrap();
        let labels=rows(Some(&draft));assert!(labels[0].label.contains("details unavailable"));assert!(labels[0].label.contains("100 reported"));assert!(!labels[0].label.contains("PRIVATE"));assert!(labels[0].removal.is_none());
        draft.files=OrdinaryCodeData::Inline((0..100).map(|index|OrdinaryCodeFileRef{path:format!("/private/file-{index}.md"),hash:"a".repeat(64)}).collect());
        let labels=rows(Some(&draft));assert_eq!(labels.iter().filter(|row|row.label.starts_with("File ")).count(),PER_KIND);assert!(labels.iter().any(|row|row.label=="Files: showing the first 20 of 100 saved records." && row.removal.is_none()));
    }
    #[test]
    fn explicit_saved_notes_keep_unicode_and_do_not_resolve_or_mutate_records(){
        let mut draft=draft();let before=serde_json::to_value(&draft).unwrap();
        assert_eq!(choices(Some(&draft)).len(),2);
        let image=detail_rows(Some(&draft),Detail::Image(0)).join("\n");assert!(image.contains("PRIVATE NOTE"));assert!(!image.contains("PRIVATE/original"));assert!(!image.contains("PRIVATE ID"));
        let browser=detail_rows(Some(&draft),Detail::Browser(0)).join("\n");assert!(browser.contains("PRIVATE NOTE"));assert!(!browser.contains("PRIVATE SELECTOR"));assert!(!browser.contains("PRIVATE TITLE"));assert!(!browser.contains("SECRET"));assert!(!browser.contains("PRIVATE COLOR"));
        assert_eq!(serde_json::to_value(&draft).unwrap(),before);
        let mut rows=vec![];note_rows(&mut rows,"Note",&OrdinaryCodeData::Inline("café 漢字 🧭 e\u{301}\r\nnext\u{202e}\0".into()),4000);assert!(rows[0].contains("café 漢字 🧭 e\u{301}\r\nnext[U+202E][U+0000]"));
        rows.clear();note_rows(&mut rows,"Note",&OrdinaryCodeData::Inline("🧭".repeat(2001)),4000);assert!(rows[0].contains("exceeds"));assert!(!rows[0].contains("🧭"));
        if let Some(OrdinaryCodeData::Inline(annotations))=&mut draft.annotations{annotations[0].note=serde_json::from_value(serde_json::json!({"kind":"contentRef","bodyRef":"PRIVATE REF","encoding":"utf8","bytes":20000,"characters":20000,"hash":"a".repeat(64)})).unwrap();}
        let unresolved=detail_rows(Some(&draft),Detail::Browser(0)).join("\n");assert!(unresolved.contains("text not loaded"));assert!(!unresolved.contains("PRIVATE REF"));assert!(!detail_rows(Some(&draft),Detail::Browser(PER_KIND)).join("\n").contains("PRIVATE"));
    }
    #[test]
    fn saved_attachment_review_identity_expires_with_owner_selection_or_revision(){
        let owner=Target{project_id:"p".into(),task_id:Some("t".into())};let review=(owner.clone(),"selection".into(),Revision(7));
        let mut loaded=(owner,"selection".into(),OrdinaryCodeShelf{draft:Some(draft()),entries:OrdinaryCodeData::Inline(vec![]),draft_revision:Revision(7)});
        assert!(matches(&review,&loaded));loaded.0.task_id=Some("other".into());assert!(!matches(&review,&loaded));loaded.0=review.0.clone();loaded.1="changed".into();assert!(!matches(&review,&loaded));loaded.1=review.1.clone();loaded.2.draft_revision=Revision(8);assert!(!matches(&review,&loaded));
    }
}
