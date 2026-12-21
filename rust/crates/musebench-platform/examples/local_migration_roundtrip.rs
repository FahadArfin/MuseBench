//! Headless acceptance for marked, disposable snapshots. Only profiles allocated
//! by this process can be rolled back. The parent reads the committed data first.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use musebench_platform::{
        artifact::{LaunchValidation, ValidatedOrdinaryCodeInputs, validate_launch},
        ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
        ordinary_profile::create_empty_migration_destination,
        process::WorkRehomeRuntime,
        storage::{
            prepare_local_migration_from_review, prepare_local_rollback,
            review_local_migration_source,
        },
    };
    use serde_json::json;
    use std::{
        io::{self, BufRead, Read, Write},
        path::PathBuf,
        sync::Arc,
    };
    use zeroize::Zeroizing;

    fn fresh(bytes: usize) -> io::Result<String> {
        let mut value = Zeroizing::new(vec![0; bytes]);
        getrandom::fill(&mut value).map_err(|_| io::Error::other("Profile entropy unavailable"))?;
        Ok(value.iter().map(|b| format!("{b:02x}")).collect())
    }

    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "--review-sources") && (2..=4).contains(&args.len()) {
        let mut eligible = true;
        for path in &args[1..] {
            match review_local_migration_source(path.as_ref()) {
                Ok(review) => {
                    let choices: Vec<_> = review.choices().iter().map(|row| &row.id).collect();
                    eligible &= !choices.is_empty();
                    println!(
                        "{}",
                        json!({"source":path,"choices":choices,"review":review.summary()})
                    );
                }
                Err(error) => {
                    eligible = false;
                    println!("{}", json!({"source":path,"error":error.to_string()}));
                }
            }
        }
        return if eligible {
            Ok(())
        } else {
            Err("One or more snapshots have no eligible local store".into())
        };
    }
    let native_fixture = args
        .first()
        .is_some_and(|arg| arg == "--native-storage-fixture");
    if (!native_fixture && !(4..=6).contains(&args.len()))
        || (native_fixture && !(3..=5).contains(&args.len()))
    {
        return Err("Expected packaged executable, manifest SHA-256, empty output parent and one to three disposable snapshot directories".into());
    }
    let parent_index = if native_fixture { 1 } else { 2 };
    let parent = PathBuf::from(&args[parent_index]);
    if !parent.is_absolute() || parent.read_dir()?.next().is_some() {
        return Err("An explicit empty output directory is required".into());
    }
    let runtime = if native_fixture {
        None
    } else {
        let LaunchValidation::Packaged(package) = validate_launch(args[0].as_ref(), &[])? else {
            return Err("A validated packaged executable is required".into());
        };
        let inputs = ValidatedOrdinaryCodeInputs::from_package(package)?;
        if inputs.manifest_sha256() != args[1] {
            return Err("The validated package differs from the selected manifest".into());
        }
        Some(WorkRehomeRuntime::new(Arc::new(inputs)))
    };
    let mut stdin = io::stdin().lock();
    for selected in &args[parent_index + 1..] {
        let source = PathBuf::from(selected);
        let destination = parent.join(format!("MuseBench-Native-{}", fresh(16)?));
        let launch = vec![
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            destination
                .to_str()
                .ok_or("Invalid destination path")?
                .to_owned(),
        ];
        let generation = fresh(16)?;
        let claim = Zeroizing::new(fresh(32)?);
        let intent = OrdinaryLaunchIntent::parse(
            &launch,
            UnverifiedOwnerClaim {
                generation: Some(&generation),
                capability: Some(&claim),
            },
        )?;
        let source_review = review_local_migration_source(&source)?;
        let root = source_review.source_snapshot().parent().and_then(std::path::Path::parent)
            .ok_or("Invalid snapshot directory")?;
        if source_review.choices().is_empty() {
            return Err("No eligible disposable stores".into());
        }
        create_empty_migration_destination(intent.profile_request(), intent.scope(), root)?;
        let plan = prepare_local_migration_from_review(source_review, &destination)?;
        let ids: Vec<_> = plan
            .choices()
            .iter()
            .map(|choice| choice.id.clone())
            .collect();
        if ids.is_empty() {
            return Err("No eligible disposable stores".into());
        }
        let committed = match &runtime {
            Some(r) => plan.commit_with_work(&ids, r),
            None => plan.commit(&ids),
        }
        .map_err(|error| {
            format!(
                "Could not publish selected stores to {}: {error}",
                destination.display()
            )
        })?;
        let token = fresh(16)?;
        let archive = if native_fixture && ids == ["finance-local"] {
            let mut reopen=launch.clone();reopen[1]="--existing-native-data-dir".into();
            let intent=OrdinaryLaunchIntent::parse(&reopen,UnverifiedOwnerClaim{generation:Some(&generation),capability:Some(&claim)})?;
            let profile=musebench_platform::ordinary_profile::OrdinaryProfile::open_existing(intent.profile_request(),intent.scope())?;
            let mut owner=musebench_platform::ordinary_profile::OrdinaryFinanceReader::open(Arc::new(profile))?;
            let mut result=Vec::new();
            for mode in ["accounts","transactions","sources"]{
                let mut offset=0;let mut all=Vec::new();
                loop {
                    let page=match mode {"sources"=>owner.archived_statement_sources(offset), _=>owner.archived_statements(mode=="transactions",offset)};
                    let Some(page)=page.map_err(|_|"Archived statements failed native readback")? else{break;};
                    all.extend(page["rows"].as_array().ok_or("Missing archive page")?.iter().cloned());
                    let Some(next)=page["nextOffset"].as_u64() else{break;};
                    if next<=offset as u64||next>25000{return Err("Invalid archive page".into());}
                    if next>=100 {break;}
                    offset=next as usize;
                }
                let count=all.len();let mut value=serde_json::Value::Array(all);value.sort_all_objects();
                use sha2::{Sha256,Digest};
                result.push(json!({"rows":count,"sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&value)?))}));
            }
            Some(result)
        }else{None};
        println!(
            "{}",
            json!({"phase":"committed","source":source,"profile":committed.profile_path,"receipt":committed.receipt_path,"selected":ids,"readbackToken":token,"archivedStatementPages":archive})
        );
        io::stdout().flush()?;
        let mut line = String::new();
        (&mut stdin).take(128).read_line(&mut line)?;
        if line.trim_end() != token {
            return Err("Readback was not acknowledged. The disposable destination and receipt are retained.".into());
        }
        let rollback = prepare_local_rollback(&destination).map_err(|error| {
            format!(
                "Could not review rollback for {}: {error}",
                destination.display()
            )
        })?;
        rollback.commit().map_err(|error| {
            format!(
                "Could not complete rollback for {}: {error}",
                destination.display()
            )
        })?;
        println!("{}", json!({"phase":"rolled-back","profile":destination}));
        io::stdout().flush()?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The local migration acceptance fixture requires Windows.");
    std::process::exit(1);
}
