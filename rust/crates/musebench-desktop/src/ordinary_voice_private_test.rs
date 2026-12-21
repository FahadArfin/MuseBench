use super::*;

#[derive(Default)]
pub(in super::super::super) struct SpeechCheck {
    step: u8,
    baseline: String,
    mode: String,
}
impl SpeechCheck {
    pub(in super::super::super) fn advance(
        &mut self,
        view: &mut OrdinaryStartupView,
        reopen: bool,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> std::result::Result<bool, String> {
        if view.busy() {
            return Ok(false);
        }
        if view.composer.state != State::Ready {
            return Ok(false);
        }
        let line = "A reviewed synthetic transcript";
        match self.step {
            0 => {
                self.baseline = view.composer.input.read(cx).value().to_string();
                self.mode = view.composer.mode.clone();
                view.probe_speech(cx);
                view.speech_action(SpeechAction::Review(SpeechRecoverySource::Native), w, cx);
            }
            1 => {
                if view.composer.voice.probing {
                    return Ok(false);
                }
                let available = view
                    .composer
                    .voice
                    .availability
                    .as_deref()
                    .ok_or("No recognizer inventory")?;
                if !available.contains("en-US") {
                    return Err(format!("Unexpected local speech inventory: {available}"));
                }
                let words = view
                    .composer
                    .voice
                    .review
                    .as_ref()
                    .ok_or("Speech review did not open")?
                    .text();
                if reopen {
                    if words != Some(line) {
                        return Err("Cold recovery did not return the retained transcript".into());
                    }
                    view.speech_action(SpeechAction::Insert, w, cx);
                } else {
                    if words.is_some() {
                        return Err("New profile already had recovered speech".into());
                    }
                    view.composer
                        .voice
                        .text
                        .update(cx, |i, cx| i.set_value(line, w, cx));
                    view.speech_action(SpeechAction::Retain, w, cx);
                }
            }
            2 if !reopen => {
                if view.composer.voice.review.as_ref().and_then(|r| r.text()) != Some(line)
                    || view.composer.voice.recording()
                {
                    return Err(
                        "Typed transcript was not retained independently of the microphone".into(),
                    );
                }
                view.composer.voice.reset();
                println!("A typed transcript was retained by the normal native composer; no microphone opened.");
                return Ok(true);
            }
            2 => {
                let saved = view.composer.owner.as_ref().ok_or("No saved draft")?.view();
                if !saved.text.ends_with(line)
                    || !view
                        .composer
                        .voice
                        .review
                        .as_ref()
                        .is_some_and(|r| r.inserted())
                {
                    return Err("Recovered words were not saved to the draft".into());
                }
                view.speech_action(SpeechAction::Retire, w, cx);
            }
            3 => {
                if view
                    .composer
                    .voice
                    .review
                    .as_ref()
                    .ok_or("No speech review")?
                    .text()
                    .is_some()
                {
                    return Err("Inserted words were not retired".into());
                }
                view.composer
                    .voice
                    .text
                    .update(cx, |i, cx| i.set_value("Discard fixture", w, cx));
                view.speech_action(SpeechAction::Retain, w, cx);
            }
            4 => {
                view.composer.voice.confirm = true;
                view.speech_action(SpeechAction::Discard, w, cx);
            }
            5 => {
                if view
                    .composer
                    .voice
                    .review
                    .as_ref()
                    .ok_or("No speech review")?
                    .text()
                    .is_some()
                {
                    return Err("Confirmed discard did not empty recovery".into());
                }
                view.composer.voice.reset();
                view.composer
                    .input
                    .update(cx, |i, cx| i.set_value(self.baseline.clone(), w, cx));
                view.composer.mode = self.mode.clone();
                view.persist_composer(Action::Save, w, cx);
            }
            _ => {
                println!("The reopened native composer inserted, retired and discarded the reviewed transcript; no microphone opened.");
                return Ok(true);
            }
        }
        self.step += 1;
        Ok(false)
    }
}
