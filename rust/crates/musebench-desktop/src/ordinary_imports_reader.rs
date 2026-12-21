use super::*;
use crate::ordinary_message_text::SourceReader;
use crate::ordinary_startup_view::import_review::attachments::{archive, Viewer};
use gpui_kit::component::input::TextareaState;
use musebench_platform::ordinary_profile::ImportMessage;
use std::ops::Range;

#[path = "ordinary_imports_reader_files.rs"]
mod files;

const MESSAGES: usize = 10;
const PART: usize = 12 * 1024;

pub(super) struct Reading {
    card: usize,
    chat: SavedImportedChat,
    current: usize,
    parts: Vec<Range<usize>>,
    part: usize,
    reader: Option<SourceReader>,
    viewer: Viewer,
    files: Option<files::Directory>,
}

fn sections(message:&ImportMessage) -> (Vec<Range<usize>>,usize) {
    let text=&message.text;
    let mut ranges=Vec::new();
    let mut start=0;
    let mut selected=0;
    loop {
        let mut end=text.len().min(start+PART);
        while !text.is_char_boundary(end) { end-=1; }
        if let Some(hit)=&message.hit {
            if hit.start<end && hit.end>end {
                // A search result remains selectable even across a part boundary.
                end=hit.end;
            }
            if (start..end).contains(&hit.start) { selected=ranges.len(); }
        }
        if text.as_bytes().get(end)==Some(&b'\n') && end>0 && text.as_bytes()[end-1]==b'\r' {
            end+=1;
        }
        ranges.push(start..end);
        if end==text.len() { break; }
        start=end;
    }
    (ranges,selected)
}

fn role(row:&ImportMessage) -> &'static str {
    match row.role.as_str() { "user"=>"User", "assistant"=>"Assistant", _=>"System" }
}

impl Reading {
    pub(super) fn new(card:usize,chat:SavedImportedChat) -> Self {
        let current=chat.messages.iter().rposition(|row|row.hit.is_some()).unwrap_or(chat.messages.len()-1);
        let (parts,part)=sections(&chat.messages[current]);
        Self{card,chat,current,parts,part,reader:None,viewer:Viewer::default(),files:None}
    }
    pub(super) fn card(&self) -> usize { self.card }
    fn message(&self) -> &ImportMessage { &self.chat.messages[self.current] }
    fn text(&self) -> &str { &self.message().text[self.parts[self.part].clone()] }

    pub(super) fn load(&mut self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>) {
        self.reader=None;
        let text=self.text();
        let bounds=&self.parts[self.part];
        let found=self.message().hit.as_ref()
            .filter(|hit|bounds.start<=hit.start && hit.end<=bounds.end)
            .map(|hit|hit.start-bounds.start..hit.end-bounds.start);
        let field=cx.new(|cx|{
            let mut input=TextareaState::new(w,cx).auto_grow(4,16);
            input.set_value(text.to_owned(),w,cx);
            input.set_readonly(true,cx);
            if let Some(range)=found { input.set_selected_range(range,cx); }
            input
        });
        if field.read(cx).value().as_ref()!=text { return; }
        let owner=cx.weak_entity();
        let source=SourceReader::new(field,text,move |entity,cx|{
            owner.upgrade().is_some_and(|view|{
                let view=view.read(cx);
                view.section==Section::Imports && !view.closing && !view.import_review.open()
                    && view.imports.reading.as_ref().and_then(|r|r.reader.as_ref())
                        .is_some_and(|s|s.owns(entity))
            })
        });
        self.reader=Some(source);
    }
    fn window(&self) -> Range<usize> {
        let len=self.chat.messages.len();
        let end=len-(len-1-self.current)/MESSAGES*MESSAGES;
        end.saturating_sub(MESSAGES)..end
    }
    fn next_hit(&self,forward:bool) -> Option<usize> {
        let n=self.chat.messages.len();
        (1..n).map(|offset|if forward {(self.current+offset)%n}else{(self.current+n-offset)%n})
            .find(|&i|self.chat.messages[i].hit.is_some())
    }
    pub(super) fn panel(
        &self,view:&OrdinaryStartupView,mut panel:Stateful<Div>,cx:&mut Context<OrdinaryStartupView>,
    ) -> Stateful<Div> {
        let Some(card)=view.imports.catalog.as_ref().and_then(|list|list.items().get(self.card)) else{return panel;};
        let serial=view.imports.generation;
        let busy=!view.imports_current(serial);
        if !view.imports.from_chat_search {
            panel=panel.child(Button::new("ordinary.imports.back").label("Back to imported chats")
                .on_activate(busy,cx.listener(move |this,_,w,cx|{
                    if !this.imports_current(serial) || this.imports.from_chat_search { return; }
                    this.imports.reading=None;
                    this.imports.generation=this.imports.generation.wrapping_add(1);
                    this.imports.notice.clear();
                    if let Some((query,_))=&this.imports.query {query.read(cx).focus_handle(cx).focus(w,cx);}
                    cx.notify();
                })));
        }
        panel=panel.child(line("ordinary.imports.title",{
                let title=plain(&card.title,512);
                if title.trim().is_empty() { "Untitled conversation".into() } else { title }
            }))
            .child(line("ordinary.imports.origin",source(card)));
        if let Some(hash)=&card.source_digest {
            panel=panel.child(line("ordinary.imports.source-digest",format!("Original file SHA-256 · {hash}")));
        }
        if card.omitted_messages!=Some(0) || card.omitted_blocks!=Some(0) {
            let count=|n:Option<u64>|n.map(|v|v.to_string()).unwrap_or_else(||"unknown".into());
            panel=panel.child(line("ordinary.imports.omissions",format!("Omitted during import · {} messages · {} blocks",
                count(card.omitted_messages),count(card.omitted_blocks))));
        }
        let row=self.message();
        let total=self.chat.messages.len();
        let label=format!("Message {} of {total} · {}{} · part {} of {}{}",self.current+1,role(row),
            row.at.as_ref().filter(|v|!v.trim().is_empty()).map(|v|format!(" · {}",plain(v,96)))
                .unwrap_or_else(||" · Date unavailable".into()),self.part+1,self.parts.len(),
            if row.truncated {" · original capture shortened"}else{""});
        panel=panel.child(line("ordinary.imports.current",label.clone()));
        if card.attachment_count > 0 {
            panel=panel.child(self.file_directory(serial,busy,cx));
        }
        let mut controls=div().flex().flex_wrap().gap_1();
        let mut targets=vec![
            ("ordinary.imports.previous-message","Previous message",self.current.checked_sub(1),None),
            ("ordinary.imports.next-message","Next message",(self.current+1<total).then_some(self.current+1),None)
        ];
        if self.parts.len()>1 {
            targets.extend([
                ("ordinary.imports.first-part","First part",(self.part>0).then_some(self.current),Some(0)),
                ("ordinary.imports.previous-part","Previous part",self.part.checked_sub(1).map(|_|self.current),self.part.checked_sub(1)),
                ("ordinary.imports.next-part","Next part",(self.part+1<self.parts.len()).then_some(self.current),Some(self.part+1)),
                ("ordinary.imports.last-part","Last part",(self.part+1<self.parts.len()).then_some(self.current),Some(self.parts.len()-1)),
            ]);
        }
        let matches=self.chat.messages.iter().filter(|m|m.hit.is_some()).count();
        if matches>0 {
            let summary=if matches==1 {"1 matching message".to_string()}else{format!("{matches} matching messages")};
            panel=panel.child(line("ordinary.imports.matches",summary));
            targets.extend([
                ("ordinary.imports.previous-hit","Previous matching message",self.next_hit(false),None),
                ("ordinary.imports.next-hit","Next matching message",self.next_hit(true),None),
            ]);
            if row.hit.is_some() && self.parts.len()>1 {
                targets.push(("ordinary.imports.show-hit","Show matched text",Some(self.current),None));
            }
        }
        for (id,name,index,part) in targets {
            controls=controls.child(Button::new(id).label(name).on_activate(busy || index.is_none(),
                cx.listener(move |this,_,w,cx| {
                    if let Some(index)=index { this.move_imported_message(serial,index,part,w,cx); }
                })));
        }
        panel=panel.child(controls);
        if !row.attachments.is_empty() {
            let current = self.current;
            panel = panel.child(self.viewer.render(&row.attachments, busy, cx, move |view, action, cx| {
                if !view.imports_current(serial) { return; }
                let Some(reader) = view.imports.reading.as_mut() else { return; };
                if reader.current != current { return; }
                let files = &reader.chat.messages[current].attachments;
                reader.viewer.apply(files, action, cx);
            }));
        }
        if let (Some(source), Some(details)) = (&card.archive, &row.details) {
            panel = panel.child(archive(source, details));
        }
        if row.text.is_empty() && !row.attachments.is_empty() {
            panel=panel.child("This message contains attachments only.");
        } else if row.text.is_empty() && row.details.is_some() {
            panel=panel.child("No message text in the export.");
        } else if let Some(reader)=&self.reader {
            panel=panel.child(reader.render(label))
                .child(Button::new("ordinary.imports.copy").label("Copy selected text")
                    .on_activate(busy,cx.listener(move |this,_,_,cx| {
                        if !this.imports_current(serial) { return; }
                        let Some(active)=&this.imports.reading else{return;};
                        let Some(source)=&active.reader else{return;};
                        let field=source.field().read(cx);
                        if field.value().as_ref()!=active.text() { return; }
                        let selection=field.selected_range();
                        let Some(excerpt)=active.text().get(selection) else{return;};
                        this.imports.notice=if excerpt.is_empty() {
                            "Select text in the message to copy an excerpt."
                        }else{
                            cx.write_to_clipboard(ClipboardItem::new_string(excerpt.to_owned()));
                            "Selected text copied."
                        }.into();
                        cx.notify();
                    })));
        } else {
            panel=panel.child(line("ordinary.imports.text",self.text().to_owned()));
        }
        let range=self.window();
        let mut page=div().flex().flex_wrap().gap_1();
        for (id,name,index) in [
            ("ordinary.imports.first","First message",Some(0)),
            ("ordinary.imports.older","Older messages",range.start.checked_sub(1)),
            ("ordinary.imports.newer","Newer messages",(range.end<total).then_some(range.end)),
            ("ordinary.imports.last","Last message",Some(total-1)),
        ] {
            page=page.child(Button::new(id).label(name).on_activate(busy || index.is_none() || index==Some(self.current),
                cx.listener(move |this,_,w,cx| {
                    if let Some(index)=index { this.move_imported_message(serial,index,None,w,cx); }
                })));
        }
        panel=panel.child(line("ordinary.imports.group",format!("Messages {}–{} of {total}",range.start+1,range.end)))
            .child(page);
        for index in range {
            let row=&self.chat.messages[index];
            let files = if row.attachments.is_empty() { String::new() }
                else { format!(" · {} attachments", row.attachments.len()) };
            let title=format!("{} · {}{}{files} · {}",index+1,role(row),
                if row.hit.is_some() {" · match"}else{""},plain(&row.text,80));
            panel=panel.child(Button::new(SharedString::from(format!("ordinary.imports.message.{index}")))
                .label(title).on_activate(busy||index==self.current,cx.listener(move |this,_,w,cx|{
                    this.move_imported_message(serial,index,None,w,cx);
                })));
        }
        panel
    }
}

impl OrdinaryStartupView {
    fn move_imported_message(
        &mut self,serial:u64,index:usize,part:Option<usize>,w:&mut Window,cx:&mut Context<Self>,
    ) {
        if !self.imports_current(serial) { return; }
        let Some(reader)=self.imports.reading.as_mut() else{return;};
        let Some(row)=reader.chat.messages.get(index) else{return;};
        if let Some(part)=part {
            if index!=reader.current || part>=reader.parts.len() {return;}
            reader.part=part;
        }else{
            reader.viewer=Viewer::default();
            reader.current=index;
            (reader.parts,reader.part)=sections(row);
        }
        if let Some(files)=reader.files.as_mut() { files.dismiss(); }
        self.imports.generation=self.imports.generation.wrapping_add(1);
        self.imports.notice.clear();
        reader.load(w,cx);
        cx.notify();
    }
}
