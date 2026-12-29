// Derive the test output root from the running binary so child processes with
// a different working directory still agree on the disposable fixture boundary.
pub fn cargo_test_target() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap();
    let parent = exe.parent().unwrap();
    let profile = if parent.ends_with("deps") {
        parent.parent().unwrap()
    } else {
        // Cargo's split build directory layout: PROFILE/build/CRATE/HASH/out.
        assert!(parent.ends_with("out"));
        let package = parent.ancestors().nth(2).unwrap();
        assert!(package.ends_with("build/musebench-platform"));
        package.ancestors().nth(2).unwrap()
    };
    profile.parent().unwrap().to_owned()
}
