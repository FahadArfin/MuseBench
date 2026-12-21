use super::*;
pub(super) fn render(state:&Value,title:SharedString,text:SharedString)->AnyElement {
    let mut panel=div().id("ordinary.spaces.preview").role(Role::Group)
        .aria_label("Shared page Markdown preview").flex().flex_col().w_full().min_w_0();
    if !title.is_empty() {panel=panel.child(div().id("ordinary.spaces.preview.title").role(Role::Heading).child(title));}
    if text.is_empty() {return panel.child("Your Markdown preview will appear here.").into_any_element();}
    let id=SharedString::from(format!("ordinary.spaces.markdown.{}.{}",state["activeId"].as_str().unwrap_or(""),state["page"]["id"].as_str().unwrap_or("draft")));
    panel.child(crate::ordinary_safe_markdown::view(id,text)).into_any_element()
}
