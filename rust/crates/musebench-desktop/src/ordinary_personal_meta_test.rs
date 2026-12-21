#[derive(Default)]
pub(super) struct FixtureJourney {
    stage: u8,
    effect: Option<mpsc::Receiver<bool>>,
    reviewed_app: Option<Action>,
}
impl FixtureJourney {
    pub(super) fn awaiting_browser_close(&self) -> bool { self.stage == 25 && self.effect.is_none() }
    fn effect(&mut self, pane: &Pane, cx: &App, script: &'static str) -> Result<(), String> {
        let tab = pane
            .selected
            .and_then(|k| pane.tab(k))
            .ok_or("Missing fixture tab")?;
        let Routes::Fixture { origin } = pane.collection_routes() else {
            return Err("Local route required".into());
        };
        if !security::fixture_url(
            &origin,
            &source_url(&tab.view.read(cx).raw().webview()).map_err(|_| "Missing fixture URL")?,
        ) {
            return Err("Loopback route required".into());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        tab.view
            .read(cx)
            .raw()
            .evaluate_script_with_callback(script, move |v| {
                let _ = tx.send(v == "true");
            })
            .map_err(|_| "Fixture page not available")?;
        self.effect = Some(rx);
        Ok(())
    }
    pub(super) fn advance(
        &mut self,
        v: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        if let Some(rx) = &self.effect {
            match rx.try_recv() {
                Ok(true) => self.effect = None,
                Err(mpsc::TryRecvError::Empty) => return Ok(false),
                _ => {
                    return Err(format!(
                        "Disposable Meta interaction failed at {}",
                        self.stage
                    ))
                }
            }
        }
        if v.section != Section::Personal {
            v.navigate_local_section(Section::Personal, w, cx);
            return Ok(false);
        }
        let pane = &v.personal_browser;
        if pane.preparing
            || pane.creating.is_some()
            || pane.meta.queued.is_some()
            || pane.meta.pending.is_some()
            || pane.meta.opened.is_some()
        {
            return Ok(false);
        }
        let state = &pane.meta;
        let find = |name: &str| {
            state
                .chats
                .iter()
                .find(|r| r.title == name)
                .cloned()
                .ok_or_else(|| format!("Missing chat {name} at {} ({})", self.stage, state.message))
        };
        let reminder = |name: &str| {
            state
                .schedules
                .iter()
                .find(|r| r.title == name)
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "Missing reminder {name} at {} ({})",
                        self.stage, state.message
                    )
                })
        };
        match self.stage{
            0=>v.request_meta(Action::History,w,cx),
            1=>{let row=find("Café Ω")?;if state.chats.len()!=3||row.local_pin||!find("Older local pin")?.local_pin||!find("Provider pin")?.provider_pin{return Err("Meta chat source or initial pins differ".into())}v.request_meta(Action::Pin(row,true),w,cx);}
            2=>{if !find("Café Ω")?.local_pin{return Err("Pin not committed".into())}v.request_meta(Action::Pin(find("Older local pin")?,false),w,cx);}
            3=>{if find("Older local pin").is_ok(){return Err("Unpin retained stale row".into())}self.effect(pane,cx,"(()=>{flip(true);return true})()")?;}
            4=>v.request_meta(Action::Pin(find("Café Ω")?,false),w,cx),
            5=>{if state.owner.is_some()||!state.chats.is_empty(){return Err("Foreign-account action kept reviewed rows".into())}v.request_meta(Action::History,w,cx);}
            6=>{if !find("Other saved pin")?.local_pin||find("Café Ω").is_ok(){return Err("Cross-account pin leaked".into())}self.effect(pane,cx,"(()=>{flip(false);return true})()")?;}
            7=>v.request_meta(Action::History,w,cx),
            8=>v.request_meta(Action::Open(find("Café Ω")?),w,cx),
            9=>{if state.selected.as_deref()!=Some(find("Café Ω")?.id.as_str()){return Err("Original Meta conversation did not open".into())}v.request_meta(Action::Schedules,w,cx);}
            10=>{if !reminder("Ambiguous")?.ambiguous||state.schedules.len()!=2{return Err("Ambiguous reminder not guarded".into())}v.request_meta(Action::Edit(reminder("Water the plant")?),w,cx);}
            11=>self.effect(pane,cx,"(()=>{const input=document.querySelector('[role=dialog] #reminder-title');if(input?.value!=='Water the plant')return false;input.value='Water the fern';document.getElementById('save-reminder').click();return true})()")?,
            12=>{v.request_meta(Action::Edit(reminder("Water the plant")?),w,cx);}
            13=>{if state.owner.is_some(){return Err("Stale reminder edit was admitted".into())}v.request_meta(Action::Schedules,w,cx);}
            14=>v.request_meta(Action::Options(reminder("Water the fern")?),w,cx),
            15=>self.effect(pane,cx,"(()=>{const menu=document.querySelector('[role=menu] #dismiss-options');if(!menu)return false;menu.click();return true})()")?,
            16=>v.request_meta(Action::New,w,cx),
            17=>self.effect(pane,cx,"document.activeElement?.getAttribute('data-testid')==='composer-input'")?,
            18=>{
                if !v.select_settings_category("connections",w,cx){return Err("Settings Connections unavailable".into());}
                v.open_settings_connections(w,cx);
            }
            19=>{
                use super::apps_document::Status::{Connected,Unconnected,Unknown};
                let rows=state.apps.as_ref().map(|v|v.2.as_slice());
                if rows!=Some(&[Connected,Unconnected,Unknown,Unknown,Unknown,Connected,Unknown,Unknown][..]){
                    return Err(format!("Scoped Meta app statuses differ: {:?} ({})",rows,state.message));
                }
                let (epoch,url,_)=state.apps.as_ref().unwrap();
                self.reviewed_app=Some(Action::ConnectApp(1,Some((*epoch,url.clone(),state.owner.clone().unwrap()))));
                self.effect(pane,cx,"(()=>{if(document.body.dataset.unexpectedConsent)return false;document.getElementById('identity').textContent='fixture.beta';return true;})()")?;
            }
            20=>v.request_meta(self.reviewed_app.take().unwrap(),w,cx),
            21=>{
                if state.apps.is_some() || state.owner.is_some(){return Err("Old account app status survived invalidation".into());}
                self.effect(pane,cx,"(()=>{if(document.getElementById('fixture-permission')||document.body.dataset.unexpectedConsent)return false;document.getElementById('identity').textContent='fixture.alpha';return true;})()")?;
            }
            22=>v.request_meta(Action::Apps,w,cx),
            23=>{
                let (_,_,rows)=state.apps.as_ref().ok_or("Missing refreshed apps")?;
                if rows.get(1)!=Some(&super::apps_document::Status::Unconnected){return Err("Gmail has no reviewed Connect status".into());}
                std::fs::OpenOptions::new().create_new(true).write(true).open("meta-connect-ready").map_err(|e|e.to_string())?;
            }
            24 if !std::path::Path::new("meta-connect-invoked.json").is_file() || state.apps.is_some() => return Ok(false),
            24=>self.effect(pane,cx,"Boolean(document.getElementById('fixture-permission') && !document.body.dataset.unexpectedConsent)")?,
            _=>return Ok(v.allow_native_close(w,cx))
        }
        self.stage += 1;
        Ok(false)
    }
}
