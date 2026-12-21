//! Own the child HWND placement in the actual clipped Code browser viewport.
use super::*;
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::{GetClientRect, GetParent, IsWindowVisible}},
};

pub(in crate::ordinary_startup_view) const PLACEMENT_BUDGET: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ordinary_startup_view) struct Target {
    host: HWND,
    dpi: f32,
    rect: [i32; 4],
    viewport: [f32; 2],
}

impl Target {
    pub(in crate::ordinary_startup_view) fn from_viewport(bounds: Bounds<Pixels>, w: &Window) -> Option<(Self, Bounds<Pixels>)> {
        if !w.is_visible() { return None; }
        let clip = bounds.intersect(&w.content_mask().bounds)
            .intersect(&Bounds::new(point(px(0.), px(0.)), w.viewport_size()));
        let scale = w.scale_factor();
        let x = f32::from(clip.origin.x);
        let y = f32::from(clip.origin.y);
        let width = f32::from(clip.size.width);
        let height = f32::from(clip.size.height);
        if ![x,y,width,height,scale].iter().all(|value| value.is_finite())
            || x<0. || y<0. || width<=0. || height<=0. || !(0.5..=8.).contains(&scale)
        { return None; }
        // Round inwards so a fractional DPI conversion never extends past the
        // GPUI clipping rectangle. A partially clipped page gets the smaller
        // real document viewport instead of drawing across neighboring controls.
        let left=(x*scale).ceil();
        let top=(y*scale).ceil();
        let right=((x+width)*scale).floor();
        let bottom=((y+height)*scale).floor();
        if right>i32::MAX as f32 || bottom>i32::MAX as f32
            || right<=left || bottom<=top { return None; }
        let rect=[left as i32,top as i32,(right-left) as i32,(bottom-top) as i32];
        if rect[2]>8192 || rect[3]>8192 || i64::from(rect[2])*i64::from(rect[3])>16_000_000 {
            return None;
        }
        let RawWindowHandle::Win32(handle)=HasWindowHandle::window_handle(w).ok()?.as_raw() else{return None};
        let host=HWND(handle.hwnd.get() as *mut std::ffi::c_void);
        let size=w.viewport_size();
        Some((Self{host,dpi:scale*96.,rect,viewport:[size.width.into(),size.height.into()]},clip))
    }

    pub(super) fn window_current(self,w:&Window)->bool {
        let Ok(handle)=HasWindowHandle::window_handle(w) else{return false};
        let RawWindowHandle::Win32(handle)=handle.as_raw() else{return false};
        let size=w.viewport_size();
        w.is_visible() && HWND(handle.hwnd.get() as *mut std::ffi::c_void)==self.host
            && w.scale_factor()*96.==self.dpi
            && [f32::from(size.width),f32::from(size.height)]==self.viewport
    }

    pub(in crate::ordinary_startup_view) fn container(self, native: &gpui_webview::WebView) -> Option<HWND> {
        let mut child=HWND::default();
        let mut host_bounds=RECT::default();
        let [x,y,width,height]=self.rect;
        unsafe {
            native.raw().controller().ParentWindow(&mut child).ok()?;
            if child.is_invalid() || GetParent(child).ok()!=Some(self.host)
                || (GetDpiForWindow(child) as f32-self.dpi).abs()>0.5
                || (GetDpiForWindow(self.host) as f32-self.dpi).abs()>0.5 {return None;}
            GetClientRect(self.host,&mut host_bounds).ok()?;
        }
        if x<host_bounds.left || y<host_bounds.top || x.checked_add(width)?>host_bounds.right
            || y.checked_add(height)?>host_bounds.bottom {return None;}
        Some(child)
    }

    pub(in crate::ordinary_startup_view) fn matches(self, native: &gpui_webview::WebView) -> bool {
        if self.container(native).is_none(){return false;}
        let Ok(actual)=native.raw().bounds() else{return false};
        let origin=actual.position.to_physical::<i32>(self.dpi as f64/96.);
        let size=actual.size.to_physical::<i32>(self.dpi as f64/96.);
        let mut controller_bounds=RECT::default();
        if unsafe{native.raw().controller().Bounds(&mut controller_bounds)}.is_err(){return false;}
        [origin.x,origin.y,size.width,size.height]==self.rect
            && [controller_bounds.left,controller_bounds.top,controller_bounds.right,controller_bounds.bottom]
                ==[0,0,self.rect[2],self.rect[3]]
    }

    pub(in crate::ordinary_startup_view) fn shown(self, native: &gpui_webview::WebView) -> bool {
        let mut visible=windows::core::BOOL::default();
        native.visible() && self.container(native).is_some_and(|child|unsafe{IsWindowVisible(child)}.as_bool())
            && unsafe{native.raw().controller().IsVisible(&mut visible)}.is_ok() && visible.as_bool()
    }

    pub(in crate::ordinary_startup_view) fn position(self, native: &gpui_webview::WebView) -> bool {
        let [x,y,width,height]=self.rect;
        native.set_bounds(wry::Rect{
            position:wry::dpi::PhysicalPosition::new(x,y).into(),
            size:wry::dpi::PhysicalSize::new(width,height).into(),
        }).is_ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome { Shown, Hidden, Retry, Failed }

impl SessionBrowser {
    pub(super) fn verified_visible_target(&self,cx:&App)->Option<Target> {
        let target=self.visible_target?;
        let native=self.web.as_ref()?.read(cx);
        (target.matches(native)&&target.shown(native)).then_some(target)
    }

    fn hide_viewport(&mut self,cx:&App)->bool {
        self.visible_target=None;
        if self.hidden_native(cx){return true;}
        self.web.as_ref().is_some_and(|view|view.read(cx).set_visible(false).is_ok())
            && self.hidden_native(cx)
    }

    fn fail_placement(&mut self,cx:&App)->Outcome {
        self.close_unverified(cx);
        Outcome::Failed
    }

    fn place_viewport(&mut self,target:Option<Target>,cx:&App)->Outcome {
        if !self.active() || self.closing {return Outcome::Hidden;}
        let Some(target)=target else {
            if !self.hide_viewport(cx){return self.fail_placement(cx);}
            self.placement=None;
            return if self.restoring {Outcome::Retry} else {Outcome::Hidden};
        };
        let Some(view)=self.web.clone() else{return self.fail_placement(cx)};
        // A stable visible rectangle never receives a redundant visibility or
        // focus transition. Otherwise hide first and verify the actual HWND.
        if !self.restoring && target.matches(view.read(cx)) && target.shown(view.read(cx)) {
            self.placement=None;
            self.visible_target=Some(target);
            return Outcome::Shown;
        }
        if !self.hide_viewport(cx){return self.fail_placement(cx);}
        let now=Instant::now();
        let until=self.placement.map_or(now+PLACEMENT_BUDGET,|(_,until)|until);
        if now>=until || self.restore_deadline.is_some_and(|deadline|now>=deadline) {
            return self.fail_placement(cx);
        }
        if target.container(view.read(cx)).is_none(){
            // DPI or parent geometry can be transient during a display move.
            self.placement=Some((None,until));
            return Outcome::Retry;
        }
        if !target.matches(view.read(cx)) {
            let requested=self.placement.and_then(|(requested,_)|requested);
            if requested!=Some(target) && !target.position(view.read(cx)){return self.fail_placement(cx);}
            // Wry uses asynchronous SetWindowPos. A successful call alone is
            // not evidence of the resulting child size or position.
            if !target.matches(view.read(cx)) {
                self.placement=Some((Some(target),until));
                return Outcome::Retry;
            }
        }
        if !self.hidden_native(cx){return self.fail_placement(cx);}
        self.placement=None;
        if self.restoring {
            return if self.finish_restore(target,cx){self.visible_target=Some(target);Outcome::Shown}else{Outcome::Failed};
        }
        let native=view.read(cx);
        if native.set_visible(true).is_ok() && target.shown(native) && target.matches(native) {
            self.visible_target=Some(target);
            Outcome::Shown
        } else {self.fail_placement(cx)}
    }
}

pub(super) struct Viewport {
    pub(super) owner: WeakEntity<OrdinaryStartupView>,
    pub(super) view: Entity<gpui_webview::WebView>,
    pub(super) signal: Rc<RefCell<security::Status>>,
    pub(super) token: Rc<()>,
}

impl Viewport {
    fn current(&self,v:&OrdinaryStartupView)->bool {
        v.session_browser_bound() && v.session_browser.active()
            && v.session_browser.web.as_ref()==Some(&self.view)
            && Rc::ptr_eq(&self.signal,&v.session_browser.status)
            && Rc::ptr_eq(&self.token,&v.session_browser.controls)
            && (!v.session_browser.notes.editing() || v.session_browser.notes.capturing())
            && !v.session_browser.request.as_ref().is_some_and(review::Review::covers_viewport)
    }
}

impl IntoElement for Viewport {
    type Element=Self;
    fn into_element(self)->Self {self}
}

impl Element for Viewport {
    type RequestLayoutState=();
    type PrepaintState=Option<Hitbox>;

    fn id(&self)->Option<ElementId>{None}
    fn source_location(&self)->Option<&'static std::panic::Location<'static>>{None}
    fn request_layout(&mut self,_:Option<&GlobalElementId>,_:Option<&InspectorElementId>,w:&mut Window,cx:&mut App)->(LayoutId,()) {
        let style=Style{size:Size::full(),flex_shrink:1.,..Default::default()};
        (w.request_layout(style,[],cx),())
    }
    fn prepaint(&mut self,_:Option<&GlobalElementId>,_:Option<&InspectorElementId>,bounds:Bounds<Pixels>,_:&mut (),w:&mut Window,cx:&mut App)->Option<Hitbox> {
        let measured=Target::from_viewport(bounds,w);
        let outcome=self.owner.update(cx,|v,cx| {
            if !self.current(v){return Outcome::Hidden;}
            let restoring=v.session_browser.restoring;
            if restoring && (!v.browser_reopen_allowed(w) || v.composer.needs_review(w,cx)
                || v.prompt_queue.dirty(w,cx)) {
                v.session_browser.close(cx);
                v.status="The private chat browser could not be restored.".into();
                cx.notify();
                return Outcome::Failed;
            }
            let approved=v.pending_browser_approval();
            if let Some((_,target))=approved.as_ref() {
                if measured.map(|(actual,_)|actual)!=Some(*target) || !v.browser_approval_valid(w,cx,*target) {
                    v.reject_pending_browser_approval(cx);
                    return Outcome::Hidden;
                }
            }
            let previous=v.session_browser.visible_target;
            let outcome=v.session_browser.place_viewport(measured.map(|(target,_)|target),cx);
            if outcome==Outcome::Failed {
                v.status="The private browser viewport could not be verified.".into();
                cx.notify();
            } else if restoring && outcome==Outcome::Shown {
                v.status="Reopened this chat’s private browser.".into();
                cx.notify();
            } else if previous!=v.session_browser.visible_target {
                // Consent controls are enabled only after actual placement.
                cx.notify();
            }
            if outcome==Outcome::Shown {
                if let Some((ticket,target))=approved {
                    let token=self.token.clone();
                    let signal=self.signal.clone();
                    let owner=v.selected.clone();
                    // Dispatch outside the layout pass once the verified page
                    // is visible. Every owner and review check is repeated.
                    cx.defer_in(w,move|v,w,cx| {
                        if v.selected==owner && Rc::ptr_eq(&token,&v.session_browser.controls)
                            && Rc::ptr_eq(&signal,&v.session_browser.status) {
                            v.dispatch_browser_approval(ticket,target,w,cx);
                        }
                    });
                }
            }
            outcome
        }).unwrap_or(Outcome::Hidden);
        if outcome==Outcome::Retry {
            let owner=self.owner.clone();
            let token=self.token.clone();
            w.on_next_frame(move|_,cx|{
                let _=owner.update(cx,|v,cx|{
                    if Rc::ptr_eq(&token,&v.session_browser.controls){cx.notify();}
                });
            });
        }
        if outcome==Outcome::Shown {
            measured.map(|(_,clip)|w.insert_hitbox(clip,HitboxBehavior::BlockMouse))
        } else {None}
    }
    fn paint(&mut self,_:Option<&GlobalElementId>,_:Option<&InspectorElementId>,_:Bounds<Pixels>,_:&mut (),hitbox:&mut Option<Hitbox>,w:&mut Window,_:&mut App) {
        let Some(hitbox)=hitbox.as_ref() else{return};
        let bounds=hitbox.bounds;
        let owner=self.owner.clone();
        let token=self.token.clone();
        let view=self.view.clone();
        // Match the ordinary WebView focus behavior, but never register a
        // native focus callback for a hidden or unverified placement.
        w.with_content_mask(Some(ContentMask{bounds}),|w|{
            w.on_mouse_event(move|event:&MouseDownEvent,_,_,cx|{
                if bounds.contains(&event.position){return;}
                if owner.upgrade().is_some_and(|owner|{
                    let v=owner.read(cx);
                    v.session_browser_current() && Rc::ptr_eq(&token,&v.session_browser.controls)
                        && v.session_browser.web.as_ref()==Some(&view)
                        && view.read(cx).visible()
                }) {let _=view.read(cx).raw().focus_parent();}
            });
        });
    }
}
