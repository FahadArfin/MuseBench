//! On-demand images for the current project chat. An off-screen page holds
//! neither textures nor file names. Decode one item at a time off the UI thread.
use super::*;
use musebench_platform::ordinary_profile::SavedChatImages;
use std::sync::atomic::{AtomicU64,Ordering};

const PAGE:usize=12;
const ZOOM:[u32;7]=[25,50,75,100,150,200,400];

// The decoder runs on a worker; waiting for a prior decode must still stop
// when the gallery closes or the request's overall deadline expires.
fn decoder_slot<'a>(lane: &'a std::sync::Mutex<()>, token: &AtomicU64, serial: u64,
    deadline: Instant) -> Option<std::sync::MutexGuard<'a, ()>> {
    loop {
        if token.load(Ordering::Acquire) != serial || Instant::now() >= deadline { return None; }
        match lane.try_lock() {
            Ok(slot) => return Some(slot),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(
                deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(20))),
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn gallery_decoder_wait_rejects_expired_and_cancelled_tickets() {
    let lane = std::sync::Mutex::new(());
    let token = AtomicU64::new(1);
    assert!(decoder_slot(&lane, &token, 1, Instant::now()).is_none());
    assert!(decoder_slot(&lane, &token, 2, Instant::now() + Duration::from_secs(1)).is_none());
    assert!(decoder_slot(&lane, &token, 1, Instant::now() + Duration::from_secs(1)).is_some());
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn gallery_contended_decoder_wait_stops_after_cancellation() {
    let lane = Arc::new(std::sync::Mutex::new(()));
    let held = lane.lock().unwrap();
    let token = Arc::new(AtomicU64::new(7));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker_lane = lane.clone();
    let worker_token = token.clone();
    let worker = std::thread::spawn(move || {
        ready_tx.send(()).unwrap();
        let acquired = decoder_slot(&worker_lane, &worker_token, 7,
            Instant::now() + Duration::from_secs(2)).is_some();
        done_tx.send(acquired).unwrap();
    });
    ready_rx.recv().unwrap();
    token.store(8, Ordering::Release);
    assert!(!done_rx.recv_timeout(Duration::from_secs(1)).unwrap());
    drop(held);
    worker.join().unwrap();
}

struct Photo {
    image: Arc<RenderImage>,
    original: (u32,u32),
    display: (u32,u32),
}
fn prepare(mut pixels:image::RgbaImage,max:u32)->Photo {
    let original=pixels.dimensions();
    let longest=original.0.max(original.1);
    if longest>max {
        let scale=|n| (u64::from(n)*u64::from(max)/u64::from(longest)).max(1) as u32;
        pixels=image::imageops::thumbnail(&pixels,scale(original.0),scale(original.1));
    }
    for px in pixels.pixels_mut() {px.0.swap(0,2);}
    let display=pixels.dimensions();
    Photo{image:Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),original,display}
}

#[derive(Default)]
pub(super) struct Gallery {
    owner:Option<Selection>,
    ticket:Arc<AtomicU64>,
    decoding:Arc<std::sync::Mutex<()>>,
    catalog:Option<Arc<SavedChatImages>>,
    start:usize,
    tiles:Vec<Option<Photo>>,
    preview:Option<(usize,Photo)>,
    zoom:Option<usize>,
    pending:bool,
    notice:String,
}
impl Gallery {
    fn next(&self)->u64 {self.ticket.fetch_add(1,Ordering::AcqRel).wrapping_add(1)}
    pub(super) fn close(&mut self) {
        self.next();
        self.owner=None;
        self.catalog=None;
        self.preview=None;
        self.tiles.clear();
        self.pending=false;
        self.notice.clear();
    }
    pub(super) fn open(&self)->bool {self.owner.is_some()}
}

#[derive(Clone,Copy)]
enum Action { Close, Reload, Page(usize), View(usize), Back, Zoom(Option<usize>) }

impl OrdinaryStartupView {
    fn gallery_owner(&self)->Option<Selection>{
        self.selected.clone().filter(|s|self.section==Section::Code && !self.closing && !self.opening
            && self.saved.sidebar.active.as_ref()==Some(s) && s.task_id.is_some())
    }
    pub(super) fn reconcile_gallery(&mut self) {
        if self.gallery.open() && self.gallery.owner!=self.gallery_owner() {self.gallery.close();}
    }
    pub(super) fn gallery_toggle(&self,cx:&mut Context<Self>)->impl IntoElement {
        let open=self.gallery.open();
        let owner=self.gallery_owner();
        Button::new("ordinary.images.toggle").label(if open {"Close chat images"}else{"Chat images"})
            .on_activate(!open && (owner.is_none() || self.busy()),cx.listener(move|v,_,w,cx|{
                if open {v.close_gallery(w,cx);}
                else if v.gallery_owner()==owner && !v.busy() && v.allow_native_navigation(w,cx) {
                    v.gallery.owner=owner.clone();
                    v.refresh_gallery(cx);
                    v.keyboard.history.focus(w,cx);
                }
            }))
    }
    pub(super) fn close_gallery(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.gallery.close();
        self.keyboard.history.focus(w,cx);
        cx.notify();
    }
    fn gallery_current(&self,serial:u64)->bool {
        self.gallery.open() && self.gallery.ticket.load(Ordering::Acquire)==serial
            && self.gallery_owner()==self.gallery.owner
    }
    fn refresh_gallery(&mut self,cx:&mut Context<Self>) {
        let Some(owner)=self.gallery_owner() else {return};
        let Some(task)=owner.task_id else {return};
        let state=&mut self.gallery;
        let serial=state.next();
        state.pending=true;
        state.tiles.clear();
        state.preview=None;
        state.catalog=None;
        state.start=0;
        state.notice="Finding images in this chat…".into();
        let profile=self.saved.profile.clone();
        let job=cx.background_executor().spawn(async move {
            SavedChatImages::read(profile,&owner.project_id,&task,Instant::now()+Duration::from_secs(9)).ok()
        });
        cx.spawn(async move |view,cx|{
            let result=job.await;
            let _=view.update(cx,|v,cx|{
                if !v.gallery_current(serial) {return;}
                v.gallery.pending=false;
                if let Some(catalog)=result {
                    v.gallery.catalog=Some(Arc::new(catalog));
                    v.gallery.notice.clear();
                    v.read_gallery_page(0,cx);
                }else{v.gallery.notice="This chat changed or its images could not be read. Refresh to try again.".into();}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn read_gallery_page(&mut self,start:usize,cx:&mut Context<Self>) {
        let Some(catalog)=self.gallery.catalog.clone() else{return};
        let count=catalog.items().len();
        if start>=count || start%PAGE!=0 {return;}
        let serial=self.gallery.next();
        self.gallery.start=start;
        self.gallery.pending=true;
        self.gallery.tiles.clear();
        self.gallery.preview=None;
        self.gallery.notice="Loading thumbnails…".into();
        let epoch=self.gallery.ticket.clone();
        let decoder=self.gallery.decoding.clone();
        cx.spawn(async move |view,cx|{
            let end=(start+PAGE).min(count);
            for index in start..end {
                if epoch.load(Ordering::Acquire)!=serial {return;}
                let source=catalog.clone();
                let token=epoch.clone();
                let lane=decoder.clone();
                let photo=cx.background_executor().spawn(async move {
                    let deadline=Instant::now()+Duration::from_secs(8);
                    let _slot=decoder_slot(&lane,&token,serial,deadline)?;
                    source.pixels(index,deadline).ok().map(|p|prepare(p,280))
                }).await;
                if !view.update(cx,|v,cx|{
                    if !v.gallery_current(serial) {return false;}
                    v.gallery.tiles.push(photo);
                    if index+1==end { v.gallery.pending=false; v.gallery.notice.clear(); }
                    cx.notify();
                    true
                }).unwrap_or(false) {return;}
            }
        }).detach();
        cx.notify();
    }
    fn show_photo(&mut self,index:usize,cx:&mut Context<Self>) {
        let Some(catalog)=self.gallery.catalog.clone() else{return};
        if index>=catalog.items().len() {return;}
        let serial=self.gallery.next();
        self.gallery.pending=true;
        self.gallery.preview=None;
        self.gallery.zoom=None;
        self.gallery.notice="Opening image…".into();
        let token=self.gallery.ticket.clone();
        let lane=self.gallery.decoding.clone();
        let job=cx.background_executor().spawn(async move{
            let deadline=Instant::now()+Duration::from_secs(12);
            let _slot=decoder_slot(&lane,&token,serial,deadline)?;
            catalog.pixels(index,deadline).ok().map(|p|prepare(p,4096))
        });
        cx.spawn(async move|view,cx|{
            let loaded=job.await;
            let _=view.update(cx,|v,cx|{
                if !v.gallery_current(serial) {return;}
                v.gallery.pending=false;
                v.gallery.preview=loaded.map(|p|(index,p));
                if v.gallery.preview.is_none() {
                    let count=v.gallery.catalog.as_ref().map_or(0,|c|c.items().len());
                    let start=v.gallery.start;
                    if v.gallery.tiles.len()<count.saturating_sub(start).min(PAGE) {
                        v.read_gallery_page(start,cx);
                        return;
                    }
                }
                v.gallery.notice=if v.gallery.preview.is_some() {String::new()}
                    else {"Image changed or unavailable. Refresh to reload the list.".into()};
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn gallery_action(&mut self,serial:u64,action:Action,w:&mut Window,cx:&mut Context<Self>) {
        if !self.gallery_current(serial) {return;}
        match action {
            Action::Close=>self.close_gallery(w,cx),
            Action::Reload=>self.refresh_gallery(cx),
            Action::Page(start)=>self.read_gallery_page(start,cx),
            Action::View(index)=>self.show_photo(index,cx),
            Action::Back=>{
                self.gallery.preview=None;
                self.gallery.zoom=None;
                let start=self.gallery.start;
                let count=self.gallery.catalog.as_ref().map_or(0,|c|c.items().len());
                if self.gallery.tiles.len()<count.saturating_sub(start).min(PAGE) { self.read_gallery_page(start,cx); }
            }
            Action::Zoom(zoom)=>self.gallery.zoom=zoom.filter(|i|*i<ZOOM.len()),
        }
        cx.notify();
    }
}
include!("ordinary_gallery_controls.rs");
