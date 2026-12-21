use super::*;
use musebench_core::billing::BillingCurrency;

fn navigate(owner: &BillingWindows, address: &str, cx: &App) -> Result<(), &'static str> {
    let w = owner
        .windows
        .get(&Destination::Reader)
        .ok_or("No reader")?
        .1
        .read(cx);
    let web = w
        .view
        .as_ref()
        .ok_or("No controller")?
        .read(cx)
        .raw()
        .webview();
    unsafe { web.Navigate(&HSTRING::from(address)) }.map_err(|_| "Fixture navigation failed")
}
fn ready(owner: &BillingWindows, address: &str, frames: usize, cx: &App) -> bool {
    owner
        .windows
        .get(&Destination::Reader)
        .is_some_and(|(_, e)| {
            let w = e.read(cx);
            let p = w.page.borrow();
            p.reader_committed
                && p.reader_enabled
                && !p.reader_tracking_lost
                && p.reader_loading_frames.is_empty()
                && p.reader_frames == frames
                && w.view
                    .as_ref()
                    .and_then(|v| reader::source(&v.read(cx).raw().webview()))
                    .as_deref()
                    == Some(address)
        })
}

#[::core::prelude::v1::test]
#[ignore = "requires an isolated non-input Windows desktop and two owned loopback origins"]
fn private_billing_reader_window() {
    private_desktop();
    let dir = std::env::current_dir().unwrap();
    let spec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("billing-fixture.json")).unwrap()).unwrap();
    let origin = |key: &str| {
        let p: u16 = spec[key].as_u64().unwrap().try_into().unwrap();
        assert_ne!(p, 0);
        format!("http://127.0.0.1:{p}")
    };
    let top = origin("port");
    let embedded = origin("framePort");
    assert_ne!(top, embedded);
    let profile_path = dir.join("disposable-profile");
    assert!(!profile_path.exists());
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        profile_path.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    let receipt = Arc::new(Mutex::new(None));
    let result = receipt.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // The ordinary app owns these child windows. Keep its fixture parent alive until
            // the final asynchronous child-controller lease settles.
            let _parent = gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| FixtureParent)
            })
            .unwrap();
            let mut owner = BillingWindows::new(profile);
            owner.session.borrow_mut().routes = Routes::ReaderFixture {
                top: top.clone(),
                embedded,
            };
            assert!(owner.read_billing(cx).is_none());
            owner.open(Destination::ApiBilling, cx).unwrap();
            let root = format!("{top}/billing");
            let one = format!("{top}/billing/?case=embedded&team_id=alpha");
            let duplicates = format!("{top}/billing/?case=duplicate&team_id=alpha");
            let auth = format!("{top}/auth");
            let absent = format!("{top}/billing/?case=absent");
            let malformed = format!("{top}/billing/?case=malformed");
            let mutating = format!("{top}/billing/?case=mutating");
            cx.spawn(async move |cx| {
                let clock = Instant::now();
                let mut stage = 0;
                let mut failure = None;
                let mut ticket: Option<async_channel::Receiver<Option<BillingObservation>>> = None;
                let mut previous = None;
                let mut link = None;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                    let done = cx.update(|cx| {
                        if clock.elapsed() > Duration::from_secs(35) && failure.is_none() {
                            failure = Some(format!("Reader phase {stage} timed out"));
                        }
                        if failure.is_none() {
                            let outcome = (|| -> Result<(), &'static str> {
                                match stage {
                                    0 if loaded(&owner, Destination::ApiBilling, cx) => {
                                        if owner.read_billing(cx).is_some() {
                                            return Err("Checkout returned a billing reader");
                                        }
                                        owner.open_reader(cx).map_err(|_| "Cannot open reader")?;
                                        stage = 1;
                                    }
                                    1 if ready(&owner, &root, 0, cx) => {
                                        let (handle, entity) =
                                            owner.windows[&Destination::Reader].clone();
                                        let id = entity.entity_id();
                                        handle
                                            .update(cx, |_, w, _| reader::set_visible(w, false))
                                            .map_err(|_| "Cannot hide reader")?;
                                        owner
                                            .open_reader(cx)
                                            .map_err(|_| "Cannot reopen reader")?;
                                        if owner.windows[&Destination::Reader].1.entity_id() != id {
                                            return Err("Reader not reused");
                                        }
                                        ticket = owner.read_billing(cx);
                                        stage = 2;
                                    }
                                    2 => {
                                        if let Some(Ok(v)) = ticket.as_ref().map(|t| t.try_recv()) {
                                            let v = v.ok_or("Top billing amounts missing")?;
                                            if v.amounts.spent != Some(1234)
                                                || v.amounts.currency != BillingCurrency::Usd
                                                || v.amounts.current_balance.is_some()
                                                || v.account_id.is_some()
                                            {
                                                return Err("Top scope projection differs");
                                            }
                                            previous = Some(v);
                                            navigate(&owner, &one, cx)?;
                                            stage = 3;
                                        }
                                    }
                                    3 if ready(&owner, &one, 2, cx) => {
                                        if owner.billing_observation_current(
                                            previous.as_ref().unwrap(),
                                            cx,
                                        ) {
                                            return Err(
                                                "Old reader observation survived navigation",
                                            );
                                        }
                                        ticket = owner.read_billing(cx);
                                        stage = 4;
                                    }
                                    4 => {
                                        if let Some(Ok(v)) = ticket.as_ref().map(|t| t.try_recv()) {
                                            let v = v.ok_or("Matching billing frame missing")?;
                                            if v.amounts.current_balance != Some(567)
                                                || v.amounts.currency != BillingCurrency::Eur
                                                || v.amounts.spent.is_some()
                                                || v.account_id.as_deref() != Some("alpha")
                                            {
                                                return Err("Billing frame scope differs");
                                            }
                                            let (id, proof) = owner
                                                .billing_link_proof(&v, cx)
                                                .ok_or("Missing verified team link")?;
                                            if id != "alpha"
                                                || !proof.load(std::sync::atomic::Ordering::Acquire)
                                            {
                                                return Err("Invalid initial team link");
                                            }
                                            link = Some(proof);
                                            navigate(&owner, &duplicates, cx)?;
                                            stage = 5;
                                        }
                                    }
                                    5 if ready(&owner, &duplicates, 2, cx) => {
                                        if link
                                            .as_ref()
                                            .unwrap()
                                            .load(std::sync::atomic::Ordering::Acquire)
                                        {
                                            return Err("Team link survived navigation");
                                        }
                                        ticket = owner.read_billing(cx);
                                        stage = 6;
                                    }
                                    6 => {
                                        if let Some(Ok(v)) = ticket.as_ref().map(|t| t.try_recv()) {
                                            if v.is_some() {
                                                return Err(
                                                    "Duplicate billing frame produced an amount",
                                                );
                                            }
                                            navigate(&owner, &root, cx)?;
                                            stage = 7;
                                        }
                                    }
                                    7 if ready(&owner, &root, 0, cx) => {
                                        ticket = owner.read_billing(cx);
                                        navigate(&owner, &auth, cx)?;
                                        stage = 8;
                                    }
                                    8 if ready(&owner, &auth, 0, cx) => {
                                        if let Some(Ok(v)) = ticket.as_ref().map(|t| t.try_recv()) {
                                            if v.is_some() || owner.read_billing(cx).is_some() {
                                                return Err("Stale or auth read returned amounts");
                                            }
                                            navigate(&owner, &absent, cx)?;
                                            stage = 9;
                                        }
                                    }
                                    9 if ready(&owner, &absent, 0, cx) => {
                                        ticket = owner.read_billing(cx);
                                        stage = 10;
                                    }
                                    10 => {
                                        if let Some(Ok(value)) =
                                            ticket.as_ref().map(|t| t.try_recv())
                                        {
                                            if value.is_some() {
                                                return Err(
                                                    "Absent labels read unrelated payment data",
                                                );
                                            }
                                            navigate(&owner, &malformed, cx)?;
                                            stage = 11;
                                        }
                                    }
                                    11 if ready(&owner, &malformed, 0, cx) => {
                                        ticket = owner.read_billing(cx);
                                        stage = 12;
                                    }
                                    12 => {
                                        if let Some(Ok(value)) =
                                            ticket.as_ref().map(|t| t.try_recv())
                                        {
                                            if value.is_some() {
                                                return Err(
                                                    "Malformed/control field returned an amount",
                                                );
                                            }
                                            navigate(&owner, &mutating, cx)?;
                                            stage = 13;
                                        }
                                    }
                                    13 if ready(&owner, &mutating, 0, cx) => {
                                        ticket = owner.read_billing(cx);
                                        stage = 14;
                                    }
                                    14 => {
                                        if let Some(Ok(value)) = ticket.as_ref().map(|t| t.try_recv()) {
                                            if value.is_some() { return Err("Mutating same-document membership remained valid"); }
                                            stage = 15;
                                        }
                                    }
                                    _ => {}
                                }
                                Ok(())
                            })();
                            if let Err(e) = outcome {
                                failure = Some(format!("{e} (stage {stage})"));
                            }
                        }
                        if (stage == 15 || failure.is_some()) && owner.close_all(cx) {
                            *result.lock().unwrap() = Some(match failure.take() {
                                None => Ok(()),
                                Some(f) => Err(f),
                            });
                            cx.quit();
                            true
                        } else if clock.elapsed() > Duration::from_secs(46) {
                            *result.lock().unwrap() =
                                Some(Err("Unconfirmed native closure".into()));
                            cx.quit();
                            true
                        } else {
                            false
                        }
                    });
                    if done {
                        break;
                    }
                }
            })
            .detach();
        });
    receipt.lock().unwrap().take().unwrap().unwrap();
    let proof = serde_json::json!({"scope":"isolated-native-billing-reader","positiveTop":true,"positiveEmbedded":true,"nestedMixedCaseLabels":true,"hiddenFieldsIgnored":true,"absentLabelsRejected":true,"malformedControlFieldsRejected":true,"sameDocumentMutationRejected":true,"duplicateRejected":true,"staleRejected":true,"checkoutIgnored":true,"linkInvalidated":true,"readerReused":true,"providerAccounts":false});
    std::fs::write(
        dir.join("billing-native-receipt.json"),
        serde_json::to_vec_pretty(&proof).unwrap(),
    )
    .unwrap();
}
