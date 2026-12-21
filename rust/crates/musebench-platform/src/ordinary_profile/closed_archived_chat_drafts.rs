// Only local drafts that can never trigger delivery on their own are eligible.
// Approval seals all task bytes. These facts are also recalculated at commit.
#[derive(PartialEq, Default, Debug)]
struct RemovalDrafts {
    unsent: usize,
    paused_goal: bool,
}

impl RemovalDrafts {
    fn inspect(db: &Connection, task: &Value, archived: bool) -> Result<Self> {
        let queued = !empty(&task["promptQueue"]);
        let paused_goal = !task["goal"].is_null();
        if !queued && !paused_goal {
            return Ok(Self::default());
        }
        if !archived
            || !cfg!(feature = "standalone-image")
            || !task["nativeSession"].is_null()
            || !empty(&task["handoffReceipts"])
            || !empty(&task["runs"])
            || !task["chatRelation"].is_null()
            || !task["check"].is_null()
            || !task["validationRun"].is_null()
            || task["runtimeBusy"] == true
        {
            return Err(Unsupported);
        }
        let keys = |v: &Value, allowed: &[&str]| {
            v.as_object()
                .is_some_and(|obj| obj.keys().all(|k| allowed.contains(&k.as_str())))
        };
        if paused_goal {
            let goal = &task["goal"];
            let driver = &goal["driver"];
            if !keys(goal, &["objective", "status", "driver"])
                || goal["status"] != "paused"
                || !super::goal::supported(goal, false)
                || !goal["objective"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && !s.contains('\0'))
                || !(driver.is_null()
                    || keys(driver, &["armed", "reason"])
                        && driver["armed"] == false
                        && (driver.get("reason").is_none()
                            || matches!(
                                driver["reason"].as_str(),
                                Some("Paused by you" | "Goal edited")
                            )))
            {
                return Err(Unsupported);
            }
        }
        if !queued {
            return Ok(Self {
                unsent: 0,
                paused_goal,
            });
        }
        if task["queuePaused"] != true || task["queueHold"] != true {
            return Err(Unsupported);
        }
        let rows = super::queue::items(task)?;
        let values = task["promptQueue"].as_array().ok_or(Unsupported)?;
        for (row, entry) in rows.iter().zip(values) {
            if !keys(
                entry,
                &[
                    "id",
                    "text",
                    "mode",
                    "revision",
                    "delivery",
                    "files",
                    "images",
                    "annotations",
                    "at",
                    "updatedAt",
                    "runOptions",
                ],
            ) || row.delivery != "ready"
                || row.attachments
                || row.text.trim().is_empty()
                || !entry["runOptions"].is_null() && !super::queue::options(&entry["runOptions"])
            {
                return Err(Unsupported);
            }
            for key in ["at", "updatedAt"] {
                if let Some(value) = entry.get(key) {
                    let iso = value
                        .as_str()
                        .filter(|s| s.len() == 24 && !s.contains('\0'))
                        .ok_or(Unsupported)?;
                    if !db.query_row(
                        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1) IS ?1",
                        [iso],
                        |r| r.get::<_, bool>(0),
                    )? {
                        return Err(Unsupported);
                    }
                }
            }
        }
        Ok(Self {
            unsent: rows.len(),
            paused_goal,
        })
    }

    fn describe(&self, summary: &mut String) {
        if self.unsent > 0 {
            summary.push_str(&format!("\nPermanently removes {} unsent prompts from the paused queue. No prompts will be sent.",self.unsent));
        }
        if self.paused_goal {
            summary.push_str("\nPermanently removes the paused goal and its objective.");
        }
    }
}

#[cfg(all(test, feature = "standalone-image"))]
#[::core::prelude::v1::test]
fn archived_draft_review_only_accepts_paused_self_contained_text() {
    let db = Connection::open_in_memory().unwrap();
    let entry = json!({"id":"queued-1","mode":"chat","text":"private question","at":"2026-12-01T10:00:00.000Z",
        "files":[],"images":[],"annotations":[],"runOptions":{"reasoning":"medium","approval":"ask"}});
    let task = json!({"queueHold":true,"queuePaused":true,"promptQueue":[entry],
        "goal":{"status":"paused","objective":"private objective","driver":{"armed":false}}});
    let review = RemovalDrafts::inspect(&db, &task, true).unwrap();
    assert_eq!(
        review,
        RemovalDrafts {
            unsent: 1,
            paused_goal: true
        }
    );
    let mut label = String::new();
    review.describe(&mut label);
    assert!(
        label.contains("1 unsent") && label.contains("paused goal") && !label.contains("private")
    );
    assert!(RemovalDrafts::inspect(&db, &task, false).is_err());
    for (key, bad) in [
        ("queueHold", json!(false)),
        ("queuePaused", json!(null)),
        ("promptQueue", json!([entry, entry])),
        ("nativeSession", json!({"status":"ready"})),
        ("runs", json!([{}])),
    ] {
        let mut changed = task.clone();
        changed[key] = bad;
        assert!(
            RemovalDrafts::inspect(&db, &changed, true).is_err(),
            "{key}"
        );
    }
    for (key, bad) in [
        ("delivery", json!("sending")),
        ("delivery", json!("unknown")),
        ("at", json!("invalid")),
        ("images", json!([{}])),
        ("workflow", json!({})),
        ("text", json!({"kind":"contentRef"})),
        ("handoff", json!({})),
        ("recentContext", json!({})),
        ("runOptions", json!({"extra":true})),
    ] {
        let mut changed = task.clone();
        changed["promptQueue"][0][key] = bad;
        assert!(
            RemovalDrafts::inspect(&db, &changed, true).is_err(),
            "{key}"
        );
    }
    for (key, bad) in [
        ("status", json!("active")),
        ("driver", json!({"armed":true})),
        ("driver", json!({"armed":false,"receipt":"unknown"})),
        ("extra", json!("opaque")),
    ] {
        let mut changed = task.clone();
        changed["goal"][key] = bad;
        assert!(
            RemovalDrafts::inspect(&db, &changed, true).is_err(),
            "{key}"
        );
    }
}
