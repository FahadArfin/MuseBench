use crate::platform_runtime::chosen::{Choice, Chooser, PreferencesFolder};

impl OrdinaryStartupView {
    pub(super) fn export_settings_preferences(
        &mut self,
        include_reasoning: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.selected_settings_category() != Some("general")
            || !self.allow_native_navigation(window, cx)
        {
            return;
        }
        let Some(review) = self.appearance.review.clone() else {
            return;
        };
        let Ok(mut picker) = Chooser::<PreferencesFolder>::open(window, cx) else {
            self.status = "The preferences export dialog could not open.".into();
            cx.notify();
            return;
        };
        self.appearance.writing = true;
        self.status = "Choose a folder for this preferences export.".into();
        cx.spawn_in(window, async move |view, cx| {
            let mut result = "Preferences export cancelled.".to_owned();
            loop {
                let step = view.update_in(cx, |this, window, cx| {
                    let current = !this.closing && this.selected_settings_category() == Some("general") &&
                        this.appearance.review.as_ref().is_some_and(|held| Arc::ptr_eq(held, &review));
                    picker.poll(current, window, cx)
                });
                match step {
                    Ok(Choice::Selected(folder, grant)) => {
                        let source = review.clone();
                        let exported = cx.background_executor().spawn(async move {
                            if include_reasoning { source.export_portable_with_reasoning(&folder, || grant.is_current()) }
                            else { source.export_portable(&folder, || grant.is_current()) }
                        }).await;
                        result = match exported {
                            Ok(name) => format!("Preferences exported to {name}."),
                            Err(_) => "Preferences export could not be confirmed. Check the chosen folder.".into(),
                        };
                        picker.finish();
                    }
                    Ok(Choice::Cancelled) if picker.failed() => {
                        result = "The selected export folder could not be verified. Choose a folder and try again.".into();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _ = view.update(cx, |this, cx| {
                this.appearance.writing = false;
                this.status = result;
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
