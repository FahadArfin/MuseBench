//! In-memory navigation over the same retained message window as the chat.
//! The selected marker is bound to a saved message, not a virtualized row index.
use super::*;
use crate::accessibility::DirectControlActivation as _;
use std::cell::Cell;

pub(in crate::ordinary_startup_view) struct Rail {
    focus:FocusHandle,
    selected:Option<(Selection,String)>,
    last_top:Option<(usize,bool)>,
    hovered:Option<String>,
    dismiss:Option<Task<()>>,
    scroll:UniformListScrollHandle,
    revealed:Cell<Option<(usize,usize)>>,
    pins:Vec<String>,
    comparing:Option<(Selection,String)>,
}
impl Rail {
    pub(in crate::ordinary_startup_view) fn new(cx:&mut Context<OrdinaryStartupView>)->Self {
        Self{focus:cx.focus_handle(),selected:None,last_top:None,hovered:None,dismiss:None,
            scroll:UniformListScrollHandle::new(),revealed:Cell::new(None),pins:Vec::new(),comparing:None}
    }
    pub(in crate::ordinary_startup_view) fn reset(&mut self) {
        self.selected=None;
        self.hovered=None;
        self.dismiss=None;
        self.last_top=None;
        self.revealed.set(None);
        self.pins.clear();
        self.comparing=None;
        self.scroll=UniformListScrollHandle::new();
    }
}
fn preview_text(text:&str,limit:usize)->Option<String> {
    let mut out=String::new();
    let mut space=false;
    let mut remaining=limit;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() { space=!out.is_empty();continue; }
        let needed=1+usize::from(space);
        if needed>remaining {out.push('\u{2026}');break;}
        if space {out.push(' ');space=false;}
        out.push(c);
        remaining-=needed;
    }
    (!out.is_empty()).then_some(out)
}

// No progress or tool row can carry a reply across the next user boundary.
fn latest_reply<'a>(following:impl Iterator<Item=(&'a str,&'a str)>)->Option<usize> {
    following.take_while(|(role,_)|*role!="user").enumerate()
        .filter_map(|(index,(role,text))|(role=="assistant"
            && text.chars().any(|c|!c.is_whitespace() && !c.is_control())).then_some(index))
        .last()
}

fn displayed(row:&Message)->&str {
    row.display_text.as_deref().unwrap_or(&row.text)
}

fn reply_for(rows:&[Message],prompt:usize)->Option<usize> {
    let following=&rows[prompt+1..];
    let index=latest_reply(following.iter().map(|row|(row.role.as_str(),displayed(row))))?;
    Some(prompt+1+index)
}

fn excerpt(row:&Message,limit:usize)->String {
    preview_text(displayed(row),limit)
        .or_else(||row.attachments.first().and_then(|a|preview_text(&a.name,80)))
        .unwrap_or_else(||"Message".to_owned())
}

#[derive(Clone)]
struct Target {
    owner:Selection,
    prompt:(String,String),
    reply:Option<(String,String)>,
}

fn identity(row:&Message)->(String,String) {
    (row.id.clone(),row.revision.clone())
}

struct RailFrame {
    owner: Selection,
    rows: Vec<usize>,
    current: usize,
    peek: Option<usize>,
    comparing: Option<usize>,
    blocked: bool,
    summary: String,
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn watch_prompt_timeline(&self,cx:&mut Context<Self>) {
        let weak=cx.weak_entity();
        self.history_viewport.state.set_scroll_handler(move |event,_,cx|{
            // GPUI has the list mutably borrowed while delivering this event.
            // Only mark the rail for redraw here. Read offsets when rendering.
            let info=(event.visible_range.start,event.is_following_tail);
            let _=weak.update(cx,|v,cx|{
                if v.prompt_rail.last_top!=Some(info) {
                    v.prompt_rail.last_top=Some(info);
                    v.prompt_rail.selected=None;
                    cx.notify();
                }
            });
        });
    }

    pub(crate) fn history_scroll_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        if mods.alt || mods.platform || mods.control || mods.shift || event.prefer_character_input
            || !self.keyboard.history.is_focused(w) || !w.is_window_active()
            || self.section != Section::Code || self.closing || self.opening || self.workspace_read_pending()
            || self.selected.is_none() || self.messages.is_empty() || native_composition()
        {
            return;
        }
        let state = &self.history_viewport.state;
        let height = state.viewport_bounds().size.height;
        if height <= px(0.) { return; }
        let page = (height - px(24.)).max(px(1.));
        match event.keystroke.key.as_str() {
            "pageup" => state.scroll_by(-page),
            "pagedown" => state.scroll_by(page),
            "home" => state.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) }),
            "end" => state.scroll_to_end(),
            _ => return,
        }
        // Keep the explicit reading pause and the list's logical anchor intact.
        // The tail mode retains its ordinary behavior when it is enabled.
        self.prompt_rail.selected = None;
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn jump_prompt(&mut self,target:&Target,reply:bool,w:&mut Window,cx:&mut Context<Self>) {
        if self.section!=Section::Code || self.selected.as_ref()!=Some(&target.owner) || self.workspace_read_pending()
            || self.gallery.open() || self.session_browser_open() {return;}
        let Some(prompt)=self.messages.iter().position(|m|m.id==target.prompt.0
            && m.revision==target.prompt.1 && m.role=="user") else{return;};
        let index=if reply {
            let Some((id,revision))=&target.reply else{return;};
            let Some(index)=reply_for(&self.messages,prompt) else{return;};
            let latest=&self.messages[index];
            if &latest.id!=id || &latest.revision!=revision {return;}
            index
        } else {prompt};
        self.prompt_rail.selected=None;
        self.prompt_rail.hovered=None;
        self.prompt_rail.dismiss=None;
        self.keyboard.history.focus(w,cx);
        self.history_viewport.state.scroll_to(ListOffset{item_ix:index,offset_in_item:px(0.)});
        if self.messages[index].offset!=0 && !self.busy() {
            self.read_body_part(self.messages[index].id.clone(),0,w,cx);
        }
        cx.notify();
    }

    fn prompt_rows(&self)->Vec<usize>{
        self.messages.iter().enumerate().filter_map(|(i,m)|(m.role=="user").then_some(i)).collect()
    }
    fn prompt_index(&self,rows:&[usize])->usize {
        if let Some((owner,id))=&self.prompt_rail.selected {
            if self.selected.as_ref()==Some(owner) {
                if let Some(i)=rows.iter().position(|&n|self.messages[n].id==*id) {return i;}
            }
        }
        if self.history_viewport.state.is_following_tail() {return rows.len().saturating_sub(1);}
        let top=self.history_viewport.state.logical_scroll_top().item_ix;
        rows.partition_point(|&n|n<=top).saturating_sub(1)
    }
    fn move_prompt(&mut self,target:&Target,e:&KeyDownEvent,w:&mut Window,cx:&mut Context<Self>){
        let mods=&e.keystroke.modifiers;
        if mods.alt || mods.platform || mods.control || self.selected.as_ref()!=Some(&target.owner) {return;}
        let owner=target.owner.clone();
        let rows=self.prompt_rows();
        if rows.is_empty(){return;}
        let current=self.prompt_index(&rows);
        let last=rows.len()-1;
        let selected=match e.keystroke.key.as_str(){
            "up"=>current.saturating_sub(1),
            "down"=>(current+1).min(last),
            "pageup"=>current.saturating_sub(5),
            "pagedown"=>(current+5).min(last),
            "home"=>0,"end"=>last,
            "enter"|"space"=>{
                let row=&self.messages[rows[current]];
                if row.id==target.prompt.0 && row.revision==target.prompt.1 {
                    self.jump_prompt(target,mods.shift && e.keystroke.key=="enter",w,cx);
                }
                w.prevent_default();cx.stop_propagation();return;
            }
            "escape"=>{
                self.prompt_rail.selected=None;
                self.keyboard.history.focus(w,cx);
                w.prevent_default();cx.stop_propagation();cx.notify();return;
            }
            _=>return,
        };
        self.prompt_rail.selected=Some((owner,self.messages[rows[selected]].id.clone()));
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn hover_prompt(&mut self, owner:&Selection, id:&str, inside:bool, cx:&mut Context<Self>) {
        if self.selected.as_ref()!=Some(owner) {return;}
        if inside {
            self.prompt_rail.dismiss=None;
            if self.prompt_rail.hovered.as_deref()!=Some(id) {
                self.prompt_rail.hovered=Some(id.to_owned());
                cx.notify();
            }
        } else if self.prompt_rail.hovered.as_deref()==Some(id) && self.prompt_rail.comparing.is_none() {
            // Let the pointer cross the small gap between the tick and the card.
            self.prompt_rail.dismiss=Some(cx.spawn(async move|this,cx|{
                cx.background_executor().timer(Duration::from_millis(140)).await;
                let _=this.update(cx,|v,cx|{v.prompt_rail.hovered=None;cx.notify();});
            }));
        }
    }

    #[cfg(all(test,feature="standalone"))]
    pub(in crate::ordinary_startup_view) fn fixture_timeline(&mut self,number:usize,jump:bool,w:&mut Window,cx:&mut Context<Self>){
        let index=self.prompt_rows()[number];
        let owner=self.selected.clone().unwrap();
        let prompt=identity(&self.messages[index]);
        if jump {
            self.jump_prompt(&Target{owner,prompt,reply:None},false,w,cx);
            assert_eq!(self.history_viewport.state.logical_scroll_top().item_ix,index);
        } else {self.hover_prompt(&owner,&prompt.0,true,cx);}
    }

    pub(in crate::ordinary_startup_view) fn prompt_timeline(&self,w:&Window,cx:&mut Context<Self>)->Option<AnyElement> {
        let owner=self.selected.clone()?;
        let rows=self.prompt_rows();
        if rows.len()<2 {return None;}
        let current=self.prompt_index(&rows);
        let key=Some((current,rows.len()));
        if self.prompt_rail.revealed.replace(key)!=key {
            self.prompt_rail.scroll.scroll_to_item(current, ScrollStrategy::Nearest);
        }
        let comparing=self.prompt_rail.comparing.as_ref().filter(|(o,_)|o==&owner)
            .and_then(|(_,id)| rows.iter().position(|&i|self.messages[i].id==*id));
        let hovered=comparing.or_else(||self.prompt_rail.hovered.as_ref().and_then(|id| rows.iter().position(|&i|self.messages[i].id==*id)));
        let focus=self.prompt_rail.focus.is_focused(w);
        let blocked=self.section!=Section::Code || self.workspace_read_pending() || self.gallery.open() || self.session_browser_open();
        let prompt=&self.messages[rows[current]];
        let reply=reply_for(&self.messages,rows[current]).map(|i|&self.messages[i]);
        let target=Target{owner:owner.clone(),prompt:identity(prompt),reply:reply.map(identity)};
        let answer=reply.map(|row|format!("Latest reply: {}. Shift+Enter jumps to the reply.",excerpt(row,180)))
            .unwrap_or_else(||"No text reply loaded.".into());
        let summary=format!("Prompt {} of {} loaded: {}. Enter jumps to the prompt. {answer}",current+1,rows.len(),excerpt(prompt,100));
        let height = (rows.len() as f32 * 11.).min(f32::from(w.viewport_size().height)*0.64).min(540.);
        let rail=div().id("ordinary.prompts.rail").role(Role::Group)
            .aria_label("Conversation timeline").aria_value(summary.clone())
            .track_focus(&crate::accessibility::tab_target(&self.prompt_rail.focus, true))
            .focus_visible(|s|s.border_1().border_color(cx.theme().ring))
            .on_key_down(cx.listener(move |v,e,w,cx|v.move_prompt(&target,e,w,cx)))
            .flex().flex_col().items_start().min_h_0().w(px(34.)).flex_shrink_0()
            .h(px(height));
        // Only build buttons, previews and callback captures for on-screen
        // markers. Keyboard navigation still indexes the complete prompt list.
        let frame = RailFrame {
            owner, rows, current, peek: hovered.or_else(||focus.then_some(current)),
            comparing, blocked, summary,
        };
        let weak = cx.weak_entity();
        let markers = uniform_list("ordinary.prompts.markers", frame.rows.len(), move |range, w, cx| {
            weak.update(cx, |view, cx| {
                range.map(|n| view.prompt_marker(n, &frame, w, cx)).collect::<Vec<_>>()
            }).unwrap_or_default()
        }).size_full().track_scroll(&self.prompt_rail.scroll);
        Some(rail.child(markers).into_any_element())
    }

    fn prompt_marker(&self, n:usize, frame:&RailFrame, w:&Window, cx:&mut Context<Self>)->AnyElement {
        let owner = &frame.owner;
        let rows = &frame.rows;
        let index = rows[n];
        let (current, peek, comparing, blocked) = (frame.current, frame.peek, frame.comparing, frame.blocked);
        let Some(msg) = self.messages.get(index).filter(|m| m.role=="user" && self.selected.as_ref()==Some(owner)) else {
            return div().h(px(11.)).into_any_element();
        };
        let distance=n.abs_diff(peek.unwrap_or(current));
        let active=n==current;
        let pinned=self.prompt_rail.pins.contains(&msg.id);
        let width=match distance {0=>26.,1=>20.,2=>15.,3=>10.,_ if active||pinned=>13.,_=>6.};
        let color=if distance==0 {cx.theme().foreground}
            else if active||pinned {cx.theme().primary}
            else {cx.theme().muted_foreground.opacity(if distance<=3 {0.78}else{0.42})};
        let reply = (peek == Some(n) && !blocked)
            .then(||reply_for(&self.messages,index)).flatten().map(|i|&self.messages[i]);
        let target=Target{owner:owner.clone(),prompt:identity(msg),reply:reply.map(identity)};
        let hover=(owner.clone(),msg.id.clone());
        let prompt=excerpt(msg,90);
        let mut tick=div().id(("ordinary.prompts.marker",index))
            .accessibility_id(format!("ordinary.prompts.marker.{index}"))
            .role(Role::Button).aria_label(format!("Prompt {} of {} · {prompt}",n+1,rows.len()))
            .cursor_pointer().relative().flex_none().w_full().h(px(11.)).pl(px(3.))
            .flex().items_center().on_hover(cx.listener(move|v,inside:&bool,_,cx|{
                v.hover_prompt(&hover.0,&hover.1,*inside,cx);
            }))
            .child(div().rounded_full().h(px(2.)).w(px(width)).bg(color));
        if peek==Some(n) && !blocked {
            let jump=target.clone();
            let response=target.clone();
            let pin=target.clone();
            let enter=target.clone();
            let pin_label=if pinned {"Unpin prompt"} else {"Pin prompt in this chat"};
            let mut card=div().id("ordinary.prompts.selection").role(Role::Group)
                .aria_label(frame.summary.clone()).absolute().left(px(33.)).top(px(-43.))
                .w(px((f32::from(w.viewport_size().width)-120.).clamp(195.,324.)))
                .occlude().flex().flex_col().gap_1().p_2().rounded(px(13.)).shadow_lg()
                .bg(cx.theme().popover).border_1().border_color(cx.theme().border)
                .on_hover(cx.listener(move|v,inside:&bool,_,cx|{
                    v.hover_prompt(&enter.owner,&enter.prompt.0,*inside,cx);
                }))
                .child(div().w_full().flex().items_center().gap_1()
                    .child(div().id("ordinary.prompt.jump").role(Role::Button).cursor_pointer()
                        .aria_label(format!("Go to prompt · {prompt}")).flex_1().min_w_0()
                        .truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(prompt)
                        .on_control_click(false,cx.listener(move|v,_,w,cx|{
                            cx.stop_propagation();v.jump_prompt(&jump,false,w,cx);
                        })))
                    .child(Button::new("ordinary.prompt.pin").ghost().compact().icon(ShellIcon::Pin)
                        .selected(pinned).tooltip(pin_label).accessibility_label(pin_label)
                        .on_activate(false,cx.listener(move|v,_,_,cx|{
                            cx.stop_propagation();
                            if v.selected.as_ref()!=Some(&pin.owner) || !v.messages.iter().any(|m|m.role=="user" && m.id==pin.prompt.0 && m.revision==pin.prompt.1){return;}
                            let pins=&mut v.prompt_rail.pins;
                            if let Some(i)=pins.iter().position(|id|id==&pin.prompt.0){pins.remove(i);}
                            else {pins.push(pin.prompt.0.clone());}
                            cx.notify();
                        }))));
            if let Some(reply)=reply {
                let body=excerpt(reply,155);
                card=card.child(div().id("ordinary.prompt.reply").role(Role::Button)
                    .aria_label(format!("Go to reply · {body}")).cursor_pointer()
                    .w_full().min_w_0().text_size(px(13.)).line_height(px(19.))
                    .text_color(cx.theme().muted_foreground).child(body)
                    .on_control_click(false,cx.listener(move|v,_,w,cx|{
                        cx.stop_propagation();v.jump_prompt(&response,true,w,cx);
                    })));
            }
            // Compare only retained text from this conversation. The current reply is
            // tied to the latest loaded prompt, never to an unrelated assistant row.
            let latest=rows.last().copied().and_then(|i|reply_for(&self.messages,i));
            if n+1<rows.len() && reply.is_some() && latest.is_some() {
                let compare_target=target.clone();
                let is_comparing=comparing==Some(n);
                card=card.child(Button::new("ordinary.prompt.compare").ghost()
                    .label(if is_comparing {"Close comparison"} else {"Compare with latest reply"})
                    .on_activate(blocked,cx.listener(move|v,_,_,cx|{
                        cx.stop_propagation();
                        if v.selected.as_ref()!=Some(&compare_target.owner)
                            || !v.messages.iter().any(|m|m.role=="user" && identity(m)==compare_target.prompt) {return;}
                        v.prompt_rail.comparing=if is_comparing {None} else {Some((compare_target.owner.clone(),compare_target.prompt.0.clone()))};
                        cx.notify();
                    })));
                if is_comparing {
                    let earlier=reply.unwrap();
                    let current=&self.messages[latest.unwrap()];
                    card=card.child(div().id("ordinary.prompt.comparison").role(Role::Group)
                        .aria_label("Reply comparison, loaded excerpts")
                        .max_h(px(250.)).overflow_y_scroll().flex().flex_col().gap_2()
                        .child(div().text_size(px(11.)).text_color(cx.theme().muted_foreground)
                            .child("Loaded excerpts · open a reply to read it in context"))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child("Earlier reply"))
                        .child(div().text_size(px(13.)).child(excerpt(earlier,1200)))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child("Latest reply"))
                        .child(div().text_size(px(13.)).child(excerpt(current,1200))));
                }
            }
            let branch=target.clone();
            card=card.child(Button::new("ordinary.prompt.branch").ghost().label("Branch to new draft")
                .on_activate(blocked || self.navigation.reviewing_navigation() || !self.navigation.request.read(cx).value().is_empty(),
                cx.listener(move|v,_,w,cx|{
                    cx.stop_propagation();
                    if v.selected.as_ref()!=Some(&branch.owner)||v.busy()||v.navigation.reviewing_navigation()||!v.navigation.request.read(cx).value().is_empty(){return;}
                    let Some(prompt)=v.messages.iter().find(|m|m.role=="user"&&identity(m)==branch.prompt).map(|m|displayed(m).to_owned()) else{return};
                    if !v.navigate_local_section(Section::Code,w,cx){return;}
                    v.destinations.welcome.reset_choice();
                    v.welcome_open=true;v.chat_focus=false;
                    v.navigation.request.update(cx,|f,cx|f.set_value(prompt,w,cx));
                    v.navigation.request.read(cx).focus_handle(cx).focus(w,cx);
                    cx.notify();
                })));
            tick=tick.child(deferred(card));
        }
        tick.on_control_click(blocked,cx.listener(move|v,_,w,cx|v.jump_prompt(&target,false,w,cx))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{latest_reply,preview_text};

    #[test]
    fn final_text_before_next_prompt_ignores_tools_and_blank_updates() {
        let rows=[("assistant","Working"),("tool","data"),("assistant","Done"),
            ("assistant"," \t\n"),("system","notice"),("user","next"),("assistant","later")];
        assert_eq!(latest_reply(rows.into_iter()),Some(2));
        assert_eq!(latest_reply(rows[3..].iter().copied()),None);
        assert_eq!(latest_reply(rows[6..].iter().copied()),Some(0));
    }

    #[test]
    fn bounded_preview_normalizes_whitespace_and_preserves_unicode() {
        let body=format!("{}hello\n\t\u{1f600} world"," ".repeat(700));
        assert_eq!(preview_text(&body,7).as_deref(),Some("hello \u{1f600}\u{2026}"));
        assert_eq!(preview_text("\n\t\0",7),None);
    }
}
