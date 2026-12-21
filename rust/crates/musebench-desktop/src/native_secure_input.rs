//! Closed synthetic native input. This does not accept/provision real credentials.
use gpui_kit::{
    base::input::InputAccessibility,
    component::{
        button::Button,
        input::{Input, InputState},
    },
    *,
};
use musebench_core::settings::{SettingsContext, SettingsStatus};
use musebench_platform::protection::SecretBytes;
use std::sync::{Arc, Mutex};

#[cfg(test)]
#[path = "native_secure_input_source_tests.rs"]
mod source_tests;

const SYNTHETIC: &str = "synthetic-settings-api-key-NOT-A-CREDENTIAL-v1";
pub const FIXTURE_CASE: &str = "synthetic-api-key-v1";

struct Entry {
    id: String,
    context: SettingsContext,
}
#[derive(Default)]
pub struct NativeSecureReceipts {
    entry: Option<Entry>,
    closed: bool,
}
impl NativeSecureReceipts {
    pub fn issue(
        &mut self,
        context: SettingsContext,
        secret: SecretBytes,
    ) -> Result<String, SettingsStatus> {
        if self.closed {
            return Err(SettingsStatus::Unavailable);
        }
        if self.entry.is_some() || secret.expose() != SYNTHETIC.as_bytes() {
            return Err(SettingsStatus::Denied);
        }
        let valid_id = |value: &str| {
            !value.is_empty()
                && value.len() <= 200
                && !value.contains("..")
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_:./-".contains(&byte))
        };
        if !valid_id(&context.scope_id)
            || !valid_id(&context.generation)
            || context.expected_revision > 9_007_199_254_740_991
            || context.account_generation > 9_007_199_254_740_991
        {
            return Err(SettingsStatus::Denied);
        }
        let mut nonce = [0u8; 32];
        getrandom::fill(&mut nonce).map_err(|_| SettingsStatus::Unavailable)?;
        let id = format!(
            "native-synthetic-{}",
            nonce
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        // Only a closed synthetic case survives; the mutable input is wiped by
        // SecretBytes::drop. No arbitrary native value enters wire or storage.
        self.entry = Some(Entry {
            id: id.clone(),
            context,
        });
        Ok(id)
    }
    pub fn consume(
        &mut self,
        id: &str,
        context: &SettingsContext,
        current: &SettingsContext,
    ) -> Result<&'static str, SettingsStatus> {
        if self.closed {
            return Err(SettingsStatus::Unavailable);
        }
        if !self.entry.as_ref().is_some_and(|entry| entry.id == id) {
            return Err(SettingsStatus::Denied);
        }
        let entry = self.entry.take().ok_or(SettingsStatus::Denied)?;
        if &entry.context != context || context != current {
            return Err(SettingsStatus::Stale);
        }
        Ok(FIXTURE_CASE)
    }
    pub fn cancel(&mut self) {
        self.entry = None;
        self.closed = true;
    }
}

pub struct NativeSecureInput {
    input: Option<Entity<InputState>>,
    context: SettingsContext,
    receipts: Arc<Mutex<NativeSecureReceipts>>,
    result: Option<Result<String, SettingsStatus>>,
}
impl NativeSecureInput {
    pub fn synthetic(
        context: SettingsContext,
        receipts: Arc<Mutex<NativeSecureReceipts>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .masked(true)
                .placeholder("Synthetic fixture value only");
            input.set_accessibility(
                InputAccessibility::new(Some(Role::TextInput))
                    .with_label(Some("Synthetic protected input".into()))
                    .with_value_exposed(false),
            );
            input
        });
        Self {
            input: Some(input),
            context,
            receipts,
            result: None,
        }
    }
    pub fn take_result(&mut self) -> Option<Result<String, SettingsStatus>> {
        self.result.take()
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.input.take() else {
            return;
        };
        // GPUI SharedString/Rope/history allocations are dropped with the entity;
        // their allocator copies cannot be certified zeroized. Never expose them.
        let secret = SecretBytes::new(input.read(cx).value().as_bytes().to_vec());
        self.result = Some(
            self.receipts
                .try_lock()
                .map_err(|_| SettingsStatus::Unavailable)
                .and_then(|mut receipts| receipts.issue(self.context.clone(), secret)),
        );
        cx.notify();
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.input = None;
        let status = match self.receipts.lock() {
            Ok(mut receipts) => {
                receipts.cancel();
                SettingsStatus::Denied
            }
            Err(_) => SettingsStatus::Unknown,
        };
        self.result = Some(Err(status));
        cx.notify();
    }
}
impl Render for NativeSecureInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut view = div().flex().flex_col().gap_2().child(
            "Synthetic secure-input fixture. Real credentials and authentication are unavailable.",
        );
        if let Some(input) = &self.input {
            view = view.child(Input::new(input)).child(
                Button::new("settings.synthetic-submit")
                    .label("Submit synthetic value")
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            );
        }
        view.child(
            Button::new("settings.synthetic-cancel")
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;
    fn context() -> SettingsContext {
        SettingsContext {
            scope_id: "project-a".into(),
            generation: "fixture".into(),
            account_generation: 0,
            expected_revision: 2,
        }
    }
    #[test]
    fn native_receipt_is_one_use_bound_to_exact_context_and_closed_intent() {
        let mut receipts = NativeSecureReceipts::default();
        let context = context();
        assert!(receipts
            .issue(
                context.clone(),
                SecretBytes::new(b"not-a-real-key".to_vec())
            )
            .is_err());
        let id = receipts
            .issue(
                context.clone(),
                SecretBytes::new(SYNTHETIC.as_bytes().to_vec()),
            )
            .unwrap();
        let mut stale = context.clone();
        stale.account_generation += 1;
        assert_eq!(
            receipts.consume(&id, &context, &stale),
            Err(SettingsStatus::Stale)
        );
        assert_eq!(
            receipts.consume(&id, &context, &context),
            Err(SettingsStatus::Denied)
        );
        let id = receipts
            .issue(
                context.clone(),
                SecretBytes::new(SYNTHETIC.as_bytes().to_vec()),
            )
            .unwrap();
        assert_eq!(receipts.consume(&id, &context, &context), Ok(FIXTURE_CASE));
        assert_eq!(
            receipts.consume(&id, &context, &context),
            Err(SettingsStatus::Denied)
        );
        receipts.cancel();
        assert!(receipts
            .issue(context, SecretBytes::new(SYNTHETIC.as_bytes().to_vec()))
            .is_err());
    }
    #[test]
    fn native_receipt_rejects_every_stale_binding_and_does_not_replace_pending_input() {
        for field in 0..4 {
            let context = context();
            let mut current = context.clone();
            match field {
                0 => current.scope_id = "project-b".into(),
                1 => current.generation = "other-host".into(),
                2 => current.account_generation += 1,
                _ => current.expected_revision += 1,
            }
            let mut receipts = NativeSecureReceipts::default();
            let id = receipts
                .issue(
                    context.clone(),
                    SecretBytes::new(SYNTHETIC.as_bytes().to_vec()),
                )
                .unwrap();
            assert_eq!(
                receipts.issue(
                    context.clone(),
                    SecretBytes::new(SYNTHETIC.as_bytes().to_vec())
                ),
                Err(SettingsStatus::Denied)
            );
            assert_eq!(
                receipts.consume("wrong-id", &context, &context),
                Err(SettingsStatus::Denied)
            );
            assert_eq!(
                receipts.consume(&id, &context, &current),
                Err(SettingsStatus::Stale)
            );
            assert_eq!(
                receipts.consume(&id, &context, &context),
                Err(SettingsStatus::Denied)
            );
        }
    }
    #[gpui_kit::test]
    fn native_submit_does_not_wait_for_busy_receipt_owner(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let receipts = Arc::new(Mutex::new(NativeSecureReceipts::default()));
        let owner = receipts.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| NativeSecureInput::synthetic(context(), owner, window, cx));
            gpui_kit::component::Root::new(input, window, cx)
        });
        let entity = root.read_with(cx, |root, _| root.view().clone().downcast::<NativeSecureInput>().unwrap());
        let guard = receipts.lock().unwrap();
        cx.update(|window, cx| {
            entity.update(cx, |entry, cx| {
                entry.input.as_ref().unwrap().update(cx, |input, cx| input.set_value(SYNTHETIC, window, cx));
                entry.submit(cx);
                assert_eq!(entry.take_result(), Some(Err(SettingsStatus::Unavailable)));
                assert!(entry.input.is_none());
            })
        });
        assert!(guard.entry.is_none());
    }
    #[gpui_kit::test]
    fn native_password_entity_masks_drops_input_and_issues_receipt(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let receipts = Arc::new(Mutex::new(NativeSecureReceipts::default()));
        let owner = receipts.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| NativeSecureInput::synthetic(context(), owner, window, cx));
            gpui_kit::component::Root::new(input, window, cx)
        });
        let entity = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<NativeSecureInput>().unwrap()
        });
        cx.update(|window, cx| {
            entity.update(cx, |entry, cx| {
                let input = entry.input.as_ref().unwrap();
                assert!(input.read(cx).presentation().is_masked());
                input.update(cx, |input, cx| input.set_value(SYNTHETIC, window, cx));
                entry.submit(cx);
                assert!(entry.input.is_none());
                let receipt = entry.take_result().unwrap().unwrap();
                assert!(!receipt.contains(SYNTHETIC));
                assert_eq!(
                    receipts
                        .lock()
                        .unwrap()
                        .consume(&receipt, &context(), &context()),
                    Ok(FIXTURE_CASE)
                );
            })
        });
    }
    #[gpui_kit::test]
    fn native_entity_cancel_revokes_captured_receipt(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let receipts = Arc::new(Mutex::new(NativeSecureReceipts::default()));
        let owner = receipts.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| NativeSecureInput::synthetic(context(), owner, window, cx));
            gpui_kit::component::Root::new(input, window, cx)
        });
        let entity = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<NativeSecureInput>().unwrap()
        });
        cx.update(|window, cx| {
            entity.update(cx, |entry, cx| {
                entry
                    .input
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(SYNTHETIC, window, cx));
                entry.submit(cx);
                let receipt = entry.take_result().unwrap().unwrap();
                entry.cancel(cx);
                assert_eq!(entry.take_result(), Some(Err(SettingsStatus::Denied)));
                let mut owner = receipts.lock().unwrap();
                assert_eq!(
                    owner.consume(&receipt, &context(), &context()),
                    Err(SettingsStatus::Unavailable)
                );
                assert!(owner.entry.is_none());
            })
        });
    }
    #[gpui_kit::test]
    fn native_entity_cancel_clears_untaken_receipt(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let receipts = Arc::new(Mutex::new(NativeSecureReceipts::default()));
        let owner = receipts.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| NativeSecureInput::synthetic(context(), owner, window, cx));
            gpui_kit::component::Root::new(input, window, cx)
        });
        let entity = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<NativeSecureInput>().unwrap()
        });
        cx.update(|window, cx| {
            entity.update(cx, |entry, cx| {
                entry
                    .input
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(SYNTHETIC, window, cx));
                entry.submit(cx);
                assert!(receipts.lock().unwrap().entry.is_some());
                entry.cancel(cx);
                assert!(entry.input.is_none());
                assert_eq!(entry.take_result(), Some(Err(SettingsStatus::Denied)));
                let owner = receipts.lock().unwrap();
                assert!(owner.entry.is_none());
                assert!(owner.closed);
            })
        });
    }
    #[gpui_kit::test]
    fn native_entity_cancel_poisoned_owner_is_unknown(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let receipts = Arc::new(Mutex::new(NativeSecureReceipts::default()));
        let owner = receipts.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| NativeSecureInput::synthetic(context(), owner, window, cx));
            gpui_kit::component::Root::new(input, window, cx)
        });
        let entity = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<NativeSecureInput>().unwrap()
        });
        cx.update(|window, cx| {
            entity.update(cx, |entry, cx| {
                entry
                    .input
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value(SYNTHETIC, window, cx));
                entry.submit(cx);
                let owner = receipts.clone();
                assert!(std::thread::spawn(move || {
                    let _lock = owner.lock().unwrap();
                    panic!("Synthetic owner poison");
                })
                .join()
                .is_err());
                entry.cancel(cx);
                assert!(entry.input.is_none());
                assert_eq!(entry.take_result(), Some(Err(SettingsStatus::Unknown)));
                assert!(receipts.is_poisoned());
            })
        });
    }
}
