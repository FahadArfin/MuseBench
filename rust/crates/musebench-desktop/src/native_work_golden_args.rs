//! Finite sealed fixture admission, separate from ordinary application modes.
use std::path::PathBuf;

pub(crate) fn selected(args: &[String]) -> Result<Option<(PathBuf, String)>, &'static str> {
    if !args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "--continuation-work-golden-fixture" | "--work-golden-plan"
        )
    }) {
        return Ok(None);
    }
    let mut seen = std::collections::HashSet::new();
    let mut path = None;
    let mut manifest = None;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if !seen.insert(flag) {
            return Err("duplicate golden fixture option");
        }
        match flag {
            "--continuation-fixture" | "--continuation-work-golden-fixture" => index += 1,
            "--fixture-root"
            | "--data-dir"
            | "--expected-manifest-sha256"
            | "--work-golden-plan" => {
                let value = args
                    .get(index + 1)
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .ok_or("golden fixture option value missing")?;
                match flag {
                    "--work-golden-plan" => path = Some(PathBuf::from(value)),
                    "--expected-manifest-sha256" => {
                        if value.len() != 64
                            || !value
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        {
                            return Err("exact sealed golden manifest required");
                        }
                        manifest = Some(value.clone());
                    }
                    _ => {}
                }
                index += 2;
            }
            _ => return Err("golden fixture cannot mix application modes"),
        }
    }
    if seen.len() != 6
        || !seen.contains("--continuation-fixture")
        || !seen.contains("--continuation-work-golden-fixture")
    {
        return Err("explicit sealed golden fixture options required");
    }
    Ok(Some((
        path.ok_or("golden plan missing")?,
        manifest.ok_or("golden manifest missing")?,
    )))
}

#[cfg(test)]
mod tests {
    use super::selected;
    fn valid() -> Vec<String> {
        [
            "--continuation-fixture",
            "--fixture-root",
            "C:/fixture",
            "--data-dir",
            "C:/fixture/profiles/p",
            "--expected-manifest-sha256",
            &"a".repeat(64),
            "--continuation-work-golden-fixture",
            "--work-golden-plan",
            "C:/fixture/profiles/p/native-golden-edit/plan.json",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }
    #[test]
    fn admits_only_explicit_sealed_golden_mode() {
        let args = valid();
        let result = selected(&args)
            .unwrap()
            .expect("golden fixture must be admitted");
        assert_eq!(result.0.to_str(), Some(args[9].as_str()));
        assert_eq!(result.1, "a".repeat(64));
        assert_eq!(selected(&["--continuation-fixture".into()]), Ok(None));
    }
    #[test]
    fn refuses_mixed_duplicate_missing_and_unsealed_modes() {
        for extra in [
            "--continuation-fixture",
            "--continuation-work-golden-fixture",
            "--allow-fixture-development",
            "--continuation-runtime-fixture",
            "--continuation-personal-fixture",
            "--continuation-platform-probe",
            "--continuation-background-tray-fixture",
            "--continuation-background-shortcut-fixture",
            "--continuation-prepare-finance",
            "--browser",
            "--benchmark-plan",
            "--continuation-plan",
            "--code-readback-fixture",
        ] {
            let mut args = valid();
            args.push(extra.into());
            assert!(selected(&args).is_err(), "must refuse {extra}");
        }
        for remove in [0usize, 1, 2, 3, 4, 5, 6, 7, 8, 9] {
            let mut args = valid();
            args.remove(remove);
            assert!(
                selected(&args).is_err(),
                "must refuse missing argument {remove}"
            );
        }
        for invalid in ["", "abc", &"A".repeat(64), &"g".repeat(64)] {
            let mut args = valid();
            args[6] = invalid.into();
            assert!(selected(&args).is_err());
        }
    }
}
