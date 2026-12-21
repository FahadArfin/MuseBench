#[test]
fn ordinary_finance_muse_prediction_uses_scoped_tool_free_job_and_stops_the_same_run() {
    use crate::process::{OrdinaryWorker, SavedTurnError};
    use crate::windows_services::VerifiedMuseExecutable;
    use std::sync::atomic::{AtomicBool, Ordering};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("finance-prediction").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let mut finance = ordinary_finance_owner::OrdinaryFinanceWorkspace::open(profile).unwrap();
    let mut review = || {
        finance
            .review_muse_question(0, "2026-11", "USD", "2026-11-30", "What was my spending?")
            .unwrap()
    };
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let fresh = review();
        let stop = AtomicBool::new(false);
        assert_eq!(
            OrdinaryWorker::run_finance_question(&fresh, &image, "wrong-selection", &stop),
            Err(SavedTurnError::Stale)
        );
        assert!(!roots.projects_dir().join("finance-questions").exists());
        assert_eq!(
            OrdinaryWorker::run_finance_question(&fresh, &image, selection, &stop).unwrap(),
            "Pinned inert answer Ω."
        );
        assert_eq!(
            OrdinaryWorker::run_finance_question(&fresh, &image, selection, &stop),
            Err(SavedTurnError::Stale)
        );
        let second = review();
        let simultaneous = review();
        let result = OrdinaryWorker::finance_prediction(&second, &image, selection, &stop, || {
            assert_eq!(
                OrdinaryWorker::run_finance_question(&simultaneous, &image, selection, &stop),
                Err(SavedTurnError::Stale)
            );
            stop.store(true, Ordering::Release)
        });
        assert!(
            stop.load(Ordering::Acquire),
            "the inert peer must have received the question before Stop"
        );
        assert_eq!(result, Err(SavedTurnError::Stale));
        assert!(fs::read_dir(roots.projects_dir().join("finance-questions"))
            .unwrap()
            .next()
            .is_none());
        assert!(!roots.data_dir().join("finance/finance.bin").exists());
        assert!(!roots.data_dir().join("musebench.sqlite").exists());
    });
}
