use super::IdleWindow;

fn through(window: &mut IdleWindow, start: u64, end: u64) {
    for now in (start..=end).step_by(1000) {
        assert!(!window.observe(now, true).unwrap());
    }
}

#[::core::prelude::v1::test]
fn does_not_finish_before_fixed_window() {
    let mut window = IdleWindow::new(400).unwrap();
    through(&mut window, 1400, 119400);
    assert!(!window.observe(120399, true).unwrap());
    assert_eq!(window.end_observation_ms, None);
    assert!(window.observe(120400, true).unwrap());
}

#[::core::prelude::v1::test]
fn preserves_raw_end_observation_jitter() {
    let mut window = IdleWindow::new(900).unwrap();
    through(&mut window, 1900, 119900);
    assert!(window.observe(120916, true).unwrap());
    assert_eq!(window.end_observation_ms, Some(120916));
    assert_eq!(window.maximum_gap_ms, 1016);
}

#[::core::prelude::v1::test]
fn missing_observations_do_not_become_idle_proof() {
    let mut window = IdleWindow::new(0).unwrap();
    assert!(window.observe(120000, true).is_err());
    assert_eq!(window.end_observation_ms, None);
    assert_eq!(window.maximum_gap_ms, 120000);
}

#[::core::prelude::v1::test]
fn invalid_current_view_is_sticky() {
    let mut window = IdleWindow::new(0).unwrap();
    let failure = window.observe(10, false).unwrap_err();
    assert_eq!(window.observe(500, true), Err(failure));
    assert_eq!(window.end_observation_ms, None);
}

#[::core::prelude::v1::test]
fn clock_rollback_is_sticky() {
    let mut window = IdleWindow::new(100).unwrap();
    window.observe(150, true).unwrap();
    assert!(window.observe(149, true).is_err());
    assert!(window.observe(600, true).is_err());
}

#[::core::prelude::v1::test]
fn overflow_is_rejected_before_start() {
    assert!(IdleWindow::new(u64::MAX - 120000).is_err());
}

#[::core::prelude::v1::test]
fn repeated_timestamp_does_not_invent_coverage() {
    let mut window = IdleWindow::new(0).unwrap();
    window.observe(0, true).unwrap();
    assert_eq!(window.observations, 1);
    assert!(window.observe(5001, true).is_err());
}

#[::core::prelude::v1::test]
fn observation_storage_and_attempts_are_bounded() {
    let mut window = IdleWindow::new(0).unwrap();
    for now in 1..120000 {
        assert!(!window.observe(now, true).unwrap());
    }
    assert!(window.observe(120000, true).unwrap());
    assert_eq!(window.observations, 481);
    assert_eq!(window.maximum_gap_ms, 250);
}

#[::core::prelude::v1::test]
fn completion_does_not_restart_or_consume_more_observations() {
    let mut window = IdleWindow::new(0).unwrap();
    through(&mut window, 1000, 119000);
    assert!(window.observe(120000, true).unwrap());
    let saved = window.clone();
    assert!(window.observe(130000, true).unwrap());
    assert_eq!(saved, window);
}

#[::core::prelude::v1::test]
fn first_failure_is_retained() {
    let mut window = IdleWindow::new(0).unwrap();
    assert_eq!(
        window.fail("source join unavailable"),
        "source join unavailable"
    );
    assert_eq!(window.fail("later failure"), "source join unavailable");
    assert!(window.observe(250, true).is_err());
}

#[::core::prelude::v1::test]
fn overdue_end_does_not_extend_the_window() {
    let mut window = IdleWindow::new(0).unwrap();
    through(&mut window, 1000, 119000);
    assert!(window.observe(125001, true).is_err());
    assert_eq!(window.end_observation_ms, None);
}
