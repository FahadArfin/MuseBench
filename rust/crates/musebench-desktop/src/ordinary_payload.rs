use musebench_platform::artifact::{validate_native_only_if_present, ValidatedNativeOnlyPackage, ValidatedOrdinaryCodeInputs};
#[cfg(not(feature="standalone"))]
use musebench_platform::artifact::{validate_launch, LaunchValidation};
use std::{error::Error, path::Path, sync::Arc};

#[derive(Clone)]
pub(crate) enum OrdinaryPayload {
    /// Local GPUI fixture without a package-selected helper.
    #[cfg(all(test, feature = "standalone"))]
    WindowFixture,
    #[cfg(not(feature = "standalone"))]
    Full(Arc<ValidatedOrdinaryCodeInputs>),
    Native(Arc<ValidatedNativeOnlyPackage>),
}

impl OrdinaryPayload {
    pub(crate) fn app_image(&self) -> std::path::PathBuf {
        let root = match self {
            #[cfg(all(test, feature = "standalone"))]
            Self::WindowFixture => return std::env::current_exe().expect("fixture process"),
            #[cfg(not(feature = "standalone"))]
            Self::Full(package) => package.directory(),
            Self::Native(package) => package.directory(),
        };
        root.join("MuseBenchPilot.exe")
    }

    pub(crate) fn for_window(executable: &Path, args: &[String]) -> Result<Self, Box<dyn Error>> {
        // Ordinary launch flags are validated by the chooser or profile intent.
        // A damaged full package cannot grant the native-only package capability.
        if let Some(package) = validate_native_only_if_present(executable, None)? {
            return Ok(Self::Native(Arc::new(package)));
        }
        #[cfg(feature = "standalone")]
        {
            let _ = args;
            return Err("This executable requires its standalone native package".into());
        }
        #[cfg(not(feature = "standalone"))]
        match validate_launch(executable, args)? {
            LaunchValidation::Packaged(package) => Ok(Self::Full(Arc::new(
                ValidatedOrdinaryCodeInputs::from_package(package)?,
            ))),
            _ => Err("An exact packaged candidate is required for ordinary Code".into()),
        }
    }

    pub(crate) fn worker(&self) -> Option<&Arc<ValidatedOrdinaryCodeInputs>> {
        match self {
            #[cfg(not(feature = "standalone"))]
            Self::Full(inputs) => Some(inputs),
            Self::Native(_) => None,
            #[cfg(all(test, feature = "standalone"))]
            Self::WindowFixture => None,
        }
    }
}

/// Handle the same independent --validate-package inspection on both layouts.
/// Other fixture and measurement commands continue through the full validator.
pub(crate) fn inspect_native(args: &[String]) -> Result<bool, Box<dyn Error>> {
    if !args.iter().any(|a| a == "--validate-package") {
        return Ok(false);
    }
    let hash = match args {
        [flag] if flag == "--validate-package" => None,
        [flag, pin, hash]
            if flag == "--validate-package" && pin == "--expected-manifest-sha256" =>
        {
            Some(hash.as_str())
        }
        [pin, hash, flag]
            if flag == "--validate-package" && pin == "--expected-manifest-sha256" =>
        {
            Some(hash.as_str())
        }
        _ => return Ok(false),
    };
    let Some(package) = validate_native_only_if_present(&std::env::current_exe()?, hash)? else {
        return Ok(false);
    };
    println!("{}", serde_json::to_string(&package)?);
    Ok(true)
}
