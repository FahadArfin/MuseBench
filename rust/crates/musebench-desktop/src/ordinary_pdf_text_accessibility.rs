//! The authenticated PDF text layer supplies both paint geometry and selectable Windows text.
use super::*;
use crate::ordinary_message_text::TextRuns;
use gpui_kit::accesskit::{ActionData, Node, NodeId, Rect, TextDirection, TextSelection};
use std::{ops::Range, sync::Weak};

struct Layout {
    text: String,
    runs: TextRuns,
    lines: Vec<Range<usize>>,
    glyph_bytes: Vec<Range<usize>>,
}

impl Layout {
    fn from_page(page:&Page)->Option<Self>{
        if page.glyphs.is_empty(){return None;}
        let mut text=String::new();
        let mut glyph_bytes=Vec::with_capacity(page.glyphs.len());
        for (i,glyph) in page.glyphs.iter().enumerate(){
            if i>0 && glyph.new_line {
                text.push('\n');
            }
            let start=text.len();
            text.push(glyph.ch);
            glyph_bytes.push(start..text.len());
        }
        let runs=TextRuns::new(&text)?;
        // A long line can have several linked accessibility runs. Map the
        // actual byte extent of each run back to its own glyph geometry.
        let mut end=0;
        let mut lines=Vec::new();
        for node in runs.nodes(){
            let start=end;
            end+=node.value()?.len();
            let first=glyph_bytes.partition_point(|g|g.end<=start);
            let last=glyph_bytes.partition_point(|g|g.start<end);
            if first>=last{return None;}
            lines.push(first..last);
        }
        Some(Self{text,runs,lines,glyph_bytes})
    }

    // Native drags use inclusive glyphs. UIA endpoints are between characters,
    // and may describe just a line break or an empty caret.
    fn glyph_selection(&self,a:usize,b:usize)->Option<(usize,usize)>{
        let (low,high)=(a.min(b),a.max(b));
        if low==high{return None;}
        let first=self.glyph_bytes.partition_point(|range|range.end<=low);
        let end=self.glyph_bytes.partition_point(|range|range.start<high);
        if first>=end{return None;}
        Some(if a<=b{(first,end-1)}else{(end-1,first)})
    }

    fn byte_selection(&self,glyphs:Option<(usize,usize)>)->(usize,usize){
        let Some((first,last))=glyphs else{return (0,0)};
        let (Some(a),Some(b))=(self.glyph_bytes.get(first),self.glyph_bytes.get(last)) else{return (0,0)};
        if first<=last{(a.start,b.end)}else{(a.end,b.start)}
    }

    fn measure(&self,mut node:Node, row:usize, page:&Page, viewport:Rect)->Node {
        let Some(line)=self.lines.get(row).and_then(|r|page.glyphs.get(r.clone())) else{return node;};
        let mut ext=[1.0_f32,1.0,0.0,0.0];
        for g in line{
            let b=g.bounds;
            ext=[ext[0].min(b[0]),ext[1].min(b[1]),ext[2].max(b[2]),ext[3].max(b[3])];
        }
        let (w,h)=(viewport.x1-viewport.x0,viewport.y1-viewport.y0);
        node.set_bounds(Rect{x0:viewport.x0+f64::from(ext[0])*w,y0:viewport.y0+f64::from(ext[1])*h,
            x1:viewport.x0+f64::from(ext[2])*w,y1:viewport.y0+f64::from(ext[3])*h});
        let (first,last)=(line[0].bounds,line[line.len()-1].bounds);
        let dx=(last[0]+last[2]-first[0]-first[2])*w as f32;
        let dy=(last[1]+last[3]-first[1]-first[3])*h as f32;
        let (lo,hi,span,reverse,dir)=if dx.abs()>=dy.abs(){
            (0,2,w as f32,dx<0.0,if dx<0.0{TextDirection::RightToLeft}else{TextDirection::LeftToRight})
        }else{
            (1,3,h as f32,dy<0.0,if dy<0.0{TextDirection::BottomToTop}else{TextDirection::TopToBottom})
        };
        let mut positions=Vec::with_capacity(line.len()+1); let mut widths=Vec::with_capacity(line.len()+1);
        for g in line{
            positions.push(if reverse {ext[hi]-g.bounds[hi]} else {g.bounds[lo]-ext[lo]}*span);
            widths.push((g.bounds[hi]-g.bounds[lo])*span);
        }
        if node.value().is_some_and(|s|s.ends_with('\n')){positions.push((ext[hi]-ext[lo])*span);widths.push(0.0);}
        // Mixed-direction glyphs retain their measured line rectangle. A
        // single-direction UIA range cannot describe their visual ordering.
        if positions.windows(2).all(|p|p[0]<=p[1]){
            node.set_text_direction(dir); node.set_character_positions(positions); node.set_character_widths(widths);
        }
        node
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pdf_linked_word_geometry_follows_each_glyph_range() {
    use crate::native_pdf_glyphs::Glyph;
    let page = Page {
        width: 600., height: 100.,
        glyphs: (0..301).map(|i| {
            let x = (i % 300) as f32 / 600.;
            Glyph {
                ch: if i == 253 { '🌙' } else { 'z' },
                bounds: [x, 0., x + 1. / 600., 0.1],
                new_line: i == 300,
            }
        }).collect(),
    };
    let layout = Layout::from_page(&page).unwrap();
    assert_eq!(layout.lines, [0..254, 254..300, 300..301]);
    let ids = [NodeId(10), NodeId(11), NodeId(12)];
    let viewport = Rect { x0: 0., y0: 0., x1: 600., y1: 100. };
    let node = layout.measure(layout.runs.linked_node(&ids, 1), 1, &page, viewport);
    assert_eq!(node.previous_on_line(), Some(ids[0]));
    assert_eq!(node.next_on_line(), None);
    assert!((node.bounds().unwrap().x0 - 254.).abs() < 0.001);
    assert_eq!(node.character_lengths().len(), 47);
    assert_eq!(node.character_widths().unwrap().len(), 47);
    let (start, end) = layout.byte_selection(Some((253, 255)));
    assert_eq!(&layout.text[start..end], "🌙zz");
    assert_eq!(layout.glyph_selection(start, end), Some((253, 255)));
    assert_eq!(layout.runs.position(&ids, end).unwrap().node, ids[1]);
}

#[derive(Default)]
pub(super) struct AccessiblePage {
    layout:RefCell<Option<(Weak<Page>,Option<Rc<Layout>>)>>,
    range:Option<(Weak<Page>,usize,usize)>,
}
impl AccessiblePage {
    fn layout(&self,page:&Arc<Page>)->Option<Rc<Layout>>{
        let mut cache=self.layout.borrow_mut();
        let key=Arc::downgrade(page);
        if cache.as_ref().is_none_or(|(old,_)|!old.ptr_eq(&key)){
            *cache=Some((key,Layout::from_page(page).map(Rc::new)));
        }
        cache.as_ref()?.1.clone()
    }
    pub(super) fn clear_selection(&mut self){self.range=None;}
    fn range(&self,page:&Arc<Page>)->Option<(usize,usize)>{
        let (owner,a,b)=self.range.as_ref()?;
        owner.ptr_eq(&Arc::downgrade(page)).then_some((*a,*b))
    }
    pub(super) fn selected(&self,page:&Arc<Page>)->Option<String>{
        let (a,b)=self.range(page)?;
        self.layout(page)?.text.get(a.min(b)..a.max(b)).map(str::to_owned)
    }
}

pub(super) fn decorate(
    raster:Stateful<Div>, v:&Viewer, page:Arc<Page>, cx:&mut Context<OrdinaryStartupView>,
)->Stateful<Div>{
    let Some(layout)=v.pdf_text.access.layout(&page) else{return raster.role(Role::Group).aria_label("Selectable PDF page");};
    let bytes=v.pdf_text.access.range(&page).unwrap_or_else(||layout.byte_selection(v.pdf_text.selection));
    let serial=v.serial; let index=v.page;
    let ids=Rc::new(RefCell::new(Vec::<NodeId>::new()));
    let action_ids=ids.clone(); let action_layout=layout.clone(); let action_page=page.clone();
    let entity=cx.entity().downgrade();
    raster.role(Role::Document).accessibility_id("ordinary.pdf.page-text").aria_label("Selectable PDF page")
        .track_focus(&crate::accessibility::tab_target(&v.pdf_text.focus, true))
        .a11y_synthetic_children(move |tree|{
            let bounds=tree.parent_node().bounds();
            tree.parent_node().set_read_only();
            let keys:Vec<_>=(0..layout.lines.len()).map(|row|tree.synthetic_node_id((serial,index,row))).collect();
            for (row,&key) in keys.iter().enumerate(){
                let node=layout.runs.linked_node(&keys,row);
                let child=match bounds{Some(viewport)=>layout.measure(node,row,&page,viewport),None=>node};
                if !tree.push_child(key,child){return;}
            }
            if let (Some(anchor),Some(focus))=(layout.runs.position(&keys,bytes.0),layout.runs.position(&keys,bytes.1)){
                tree.parent_node().set_text_selection(TextSelection{anchor,focus});
            }
            *ids.borrow_mut()=keys;
        })
        .on_a11y_action(AccessibleAction::SetTextSelection,move|data,window,cx|{
            let Some(ActionData::SetTextSelection(selection))=data else{return;};
            let Some(entity)=entity.upgrade() else{return;};
            let keys=action_ids.borrow();
            let (Some(a),Some(b))=(action_layout.runs.offset(&keys,selection.anchor),action_layout.runs.offset(&keys,selection.focus)) else{return;};
            entity.update(cx,|s,cx|{
                let Some(v)=s.document_viewer.as_mut().filter(|v|v.serial==serial && v.page==index && !v.pending && !v.saving &&
                    !v.comments.active && v.pdf_text.enabled && v.raster.as_ref().is_some_and(|(_,w,h)| action_page.matches_raster(*w,*h)) &&
                    v.pdf_text.page.as_ref().is_some_and(|p|Arc::ptr_eq(p,&action_page))) else{return;};
                v.pdf_text.dragging=false;
                v.pdf_text.access.range=Some((Arc::downgrade(&action_page),a,b));
                v.pdf_text.selection=action_layout.glyph_selection(a,b);
                v.pdf_text.focus.focus(window,cx);
                window.notify_text_selection_changed(&v.pdf_text.focus);
                cx.notify();
            });
        })
}
