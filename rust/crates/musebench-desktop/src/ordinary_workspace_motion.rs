//! Short, non-blocking motion for the native product shell. No splash window,
//! sleeps, delayed input, or background timer is required.
use super::*;

#[derive(Default)]
pub(super) struct WorkspaceMotion {
    last: Option<(Section, bool)>,
    launch: Option<Instant>,
    page: Option<Instant>,
    toggle: Option<(Instant, f32)>,
    queued: bool,
    chat: Option<Selection>,
    marker_start: Option<Instant>,
    pub(super) marker_age: Option<Duration>,
    pub(super) animate_activity: bool,
    pub(super) intro: f32,
    pub(super) position: f32,
    pub(super) opacity: f32,
}

fn progress(now: Instant, start: Instant, seconds: f32) -> f32 {
    (now.saturating_duration_since(start).as_secs_f32() / seconds).min(1.)
}

fn ease(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl WorkspaceMotion {
    fn sample_marker(&mut self, now: Instant, selected: Option<&Selection>, enabled: bool) {
        if self.chat.as_ref() != selected {
            self.chat = selected.cloned();
            self.marker_start = selected.and_then(|s| s.task_id.as_ref()).map(|_| now);
        }
        self.marker_age = self.marker_start
            .map(|start| now.saturating_duration_since(start))
            .filter(|&age| enabled && age < Duration::from_millis(160));
        if self.marker_age.is_none() { self.marker_start = None; }
    }

    fn sample(&mut self, now: Instant, section: Section, muse: bool, enabled: bool) -> bool {
        let target = if muse { 0. } else { 1. };
        let previous = self.last.replace((section, muse));
        if !enabled {
            self.launch = None;
            self.page = None;
            self.toggle = None;
        } else if let Some((last, personal)) = previous {
            if last != section || personal != muse {
                self.launch = None;
                self.page = Some(now);
            }
            if personal != muse {
                self.toggle = Some((now, self.position));
            }
        } else if muse && section == Section::Personal {
            self.launch = Some(now);
        }
        self.intro = self.launch.map_or(1., |start| progress(now,start,0.68));
        if self.intro >= 1. { self.launch = None; }
        let fade = self.page.map_or(1., |start| progress(now,start,0.14));
        self.opacity = 0.93 + 0.07 * ease(fade);
        if fade >= 1. { self.page=None; }
        self.position = if let Some((start, from)) = self.toggle {
            let t = progress(now,start,0.19);
            if t >= 1. { self.toggle=None; }
            from + (target-from) * ease(t)
        } else { target };
        self.launch.is_some() || self.page.is_some() || self.toggle.is_some()
    }
}

impl OrdinaryStartupView {
    pub(super) fn animate_workspace(&mut self, window:&mut Window, cx:&mut Context<Self>) {
        let enabled = !cx.reduce_motion() && !cx.theme().motion.duration_normal.is_zero() && !self.closing
            && self.saved.inputs.worker().is_none() && window.is_visible();
        self.motion.animate_activity = enabled && window.is_window_active() && !cx.reduce_motion();
        if self.motion.last.is_none() && !window.is_visible() {
            self.motion.opacity=1.;
            self.motion.intro=1.;
            self.motion.position=if self.personal_product {0.} else {1.};
            return;
        }
        let now = Instant::now();
        let active=self.motion.sample(now,self.section,self.personal_product,enabled);
        self.motion.sample_marker(now, self.selected.as_ref(), self.motion.animate_activity && self.section == Section::Code);
        if (active || self.motion.marker_age.is_some()) && !self.motion.queued {
            self.motion.queued=true;
            let weak=cx.entity().downgrade();
            window.on_next_frame(move |_,cx| {
                let _=weak.update(cx,|view,cx|{
                    view.motion.queued=false;
                    cx.notify();
                });
            });
        }
    }

    pub(super) fn launch_mark(&self) -> Div {
        // The highlight follows the centreline of the original 24-unit Meta
        // silhouette. The mark itself keeps its aspect ratio and always occupies
        // the final layout slot, including while the user is already typing.
        let t=self.motion.intro;
        let size=60. - 14. * (1. - ease((t*2.5).min(1.)));
        let mut stage=div().relative().size(px(60.)).flex_none().flex().items_center().justify_center()
            .child(div().opacity(0.18 + 0.82 * ease((t*2.).min(1.))).child(workspace_rail::meta_mark(size)));
        if t < 1. {
            let peak = (t * 6.).min(1.).min((1.-t)*6.);
            for i in (0..6).rev() {
                let u=(t - i as f32 * 0.009).max(0.);
                let (x,y)=mark_point(u);
                let radius=2.45 - i as f32 * 0.25;
                stage=stage.child(div().absolute().rounded_full()
                    .size(px(radius*2.)).left(px(30.+(x-12.)*size/24.-radius))
                    .top(px(30.+(y-12.)*size/24.-radius))
                    .bg(rgb(0xccefff)).opacity(peak*(1.-i as f32/6.)));
            }
        }
        stage
    }
}

fn mark_point(t: f32) -> (f32,f32) {
    const PATH: [[(f32,f32);4];6] = [
        [(12.,10.),(14.,7.),(15.,5.),(17.3,5.)],
        [(17.3,5.),(22.3,5.),(25.8,18.6),(19.9,18.6)],
        [(19.9,18.6),(16.9,18.6),(15.,14.4),(12.,10.)],
        [(12.,10.),(9.8,6.7),(8.5,5.3),(6.9,5.3)],
        [(6.9,5.3),(1.1,5.3),(-1.3,18.6),(4.4,18.6)],
        [(4.4,18.6),(7.3,18.6),(8.5,15.8),(12.,10.)],
    ];
    let t=t*6.;
    let idx=(t as usize).min(5);
    let u=t-idx as f32;
    let v=1.-u;
    let c=[v*v*v,3.*v*v*u,3.*v*u*u,u*u*u];
    PATH[idx].iter().zip(c).fold((0.,0.),|(x,y),(&(a,b),k)|(x+a*k,y+b*k))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn workspace_motion_interrupts_and_settles() {
    let mut motion=WorkspaceMotion::default();
    let now=Instant::now();
    assert!(motion.sample(now,Section::Personal,true,true));
    assert!(motion.sample(now,Section::Code,false,true));
    assert_eq!(motion.intro,1.);
    let mid=now+Duration::from_millis(72);
    assert!(motion.sample(mid,Section::Code,false,true));
    let at=motion.position;
    assert!(at>0. && at<1.);
    assert!(motion.sample(mid,Section::Personal,true,true));
    assert_eq!(motion.position,at);
    assert!(!motion.sample(mid,Section::Personal,true,false));
    assert_eq!((motion.position,motion.opacity,motion.intro),(0.,1.,1.));
    assert!(!motion.sample(mid,Section::Personal,true,true));
    assert_eq!(mark_point(0.),mark_point(1.));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn workspace_motion_marker_only_restarts_for_a_new_chat() {
    let mut motion = WorkspaceMotion::default();
    let now = Instant::now();
    let mut selection = Selection { project_id: "p".into(), task_id: Some("chat".into()) };
    motion.sample_marker(now, Some(&selection), true);
    assert_eq!(motion.marker_age, Some(Duration::ZERO));
    motion.sample_marker(now + Duration::from_secs(1), Some(&selection), true);
    assert!(motion.marker_age.is_none());
    selection.task_id = Some("other".into());
    motion.sample_marker(now + Duration::from_secs(2), Some(&selection), true);
    assert_eq!(motion.marker_age, Some(Duration::ZERO));
    for enabled in [false, true] {
        motion.sample_marker(now + Duration::from_millis(2010), Some(&selection), enabled);
        assert!(motion.marker_age.is_none());
    }
}
