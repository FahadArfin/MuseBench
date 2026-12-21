use crate::accessibility::DirectControlActivation as _;

impl OrdinaryStartupView {
    pub(super) fn render_gallery(&self,cx:&mut Context<Self>)->impl IntoElement {
        let state=&self.gallery;
        let serial=state.ticket.load(Ordering::Acquire);
        let button=|id:&str,label:&str,disabled:bool,action:Action|{
            Button::new(SharedString::from(format!("ordinary.images.{id}"))).label(label.to_owned())
                .on_activate(disabled,cx.listener(move|v,_,w,cx| v.gallery_action(serial,action,w,cx)))
        };
        let mut panel=div().id("ordinary.images").role(Role::Group).aria_label("Images in this chat")
            .track_focus(&self.keyboard.history).min_h_0().flex_1().min_w_0().overflow_y_scroll()
            .flex().flex_col().gap_3().p_2()
            .child(div().flex().flex_wrap().gap_2().items_center()
                .child(div().id("ordinary.images.heading").role(Role::Heading).text_lg().child("Images in this chat"))
                .child(button("close","Return to chat",false,Action::Close))
                .child(button("refresh","Refresh images",state.pending,Action::Reload)));
        if !state.notice.is_empty() {
            panel=panel.child(div().id("ordinary.images.notice").role(Role::Status)
                .aria_label(state.notice.clone()).child(state.notice.clone()));
        }
        let Some(catalog)=&state.catalog else{return panel};
        let items=catalog.items();
        if catalog.omitted()>0 {panel=panel.child(format!("{} additional images omitted.",catalog.omitted()));}
        if items.is_empty() {return panel.child("No uploaded or captured images in this chat yet.");}
        if let Some((index,photo))=&state.preview {
            let index=*index;
            let tile=&items[index];
            let title=tile.path.as_ref().unwrap_or(&tile.name);
            let step=state.zoom.unwrap_or(3);
            let mut picture=div().id("ordinary.images.large").role(Role::Image).aria_label(title.clone()).flex_none();
            if let Some(n)=state.zoom {
                let scale=ZOOM[n] as f32/100.;
                picture=picture.w(px(photo.display.0 as f32*scale)).h(px(photo.display.1 as f32*scale));
            } else { picture=picture.w_full().h(px(photo.display.1.clamp(100,560) as f32)); }
            panel=panel.child(format!("{title} · {} × {} · {} of {}",photo.original.0,photo.original.1,index+1,items.len()))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("back","Back to images",false,Action::Back))
                    .child(button("previous","Previous image",index==0,Action::View(index.saturating_sub(1))))
                    .child(button("next","Next image",index+1>=items.len(),Action::View(index+1)))
                    .child(button("fit","Fit",state.zoom.is_none(),Action::Zoom(None)))
                    .child(button("actual","100%",state.zoom==Some(3),Action::Zoom(Some(3))))
                    .child(button("out","Zoom out",step==0,Action::Zoom(Some(step.saturating_sub(1)))))
                    .child(button("in","Zoom in",step+1>=ZOOM.len(),Action::Zoom(Some(step+1))))
                    .child(state.zoom.map_or_else(||"Fit".to_string(),|i|format!("{}%",ZOOM[i]))))
                .child(div().id(SharedString::from(format!("ordinary.images.pan.{index}.{:?}",state.zoom)))
                    .w_full().min_w_0().h(px(560.)).flex_shrink_0().overflow_scroll()
                    .child(picture.child(img(photo.image.clone()).size_full().object_fit(ObjectFit::Contain))));
            if photo.display!=photo.original {panel=panel.child("Preview scaled to 4,096 pixels on the longest side.");}
            return panel;
        }
        let end=(state.start+PAGE).min(items.len());
        panel=panel.child(div().flex().flex_wrap().gap_2()
            .child(button("earlier","Previous page",state.start==0,Action::Page(state.start.saturating_sub(PAGE))))
            .child(format!("{}–{end} of {}",state.start+1,items.len()))
            .child(button("later","Next page",end>=items.len(),Action::Page(end))));
        let mut grid=div().flex().flex_wrap().gap_3();
        for (i,tile) in items[state.start..end].iter().enumerate() {
            let index=state.start+i;
            let photo=state.tiles.get(i);
            let caption=match tile.kind.as_str() {"created"=>"Created in chat","modified"=>"Modified in chat",_=>"Uploaded"};
            let mut cell=div().w(px(192.)).flex().flex_col().gap_1().flex_shrink_0();
            if let Some(Some(photo))=photo {
                let preview=img(photo.image.clone()).size_full().object_fit(ObjectFit::Contain);
                cell=cell.child(div().id(("ordinary.images.tile",index))
                    .accessibility_id(format!("ordinary.images.tile.{index}"))
                    .role(Role::Button).aria_label(format!("View image {}",tile.name))
                    .h(px(128.)).w_full().cursor_pointer().child(preview)
                    .on_control_click(false,cx.listener(move |v,_,w,cx|v.gallery_action(serial,Action::View(index),w,cx))));
            } else {
                cell=cell.child(div().h(px(128.)).child(if photo.is_none() {"Loading…"} else {"Unavailable or changed"}));
            }
            grid=grid.child(cell.child(button(&format!("view.{index}"),&tile.name,
                photo.is_none_or(|p|p.is_none()),Action::View(index))).child(caption));
        }
        panel.child(grid)
    }
}
