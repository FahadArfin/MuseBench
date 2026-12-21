#[cfg(windows)]
fn ordinary_launch_intent(args: &[String]) -> Result<musebench_platform::ordinary_admission::OrdinaryLaunchIntent, Box<dyn std::error::Error>> {
    use musebench_platform::ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim};
    use zeroize::Zeroizing;
    let mut random=Zeroizing::new([0u8;48]);getrandom::fill(&mut *random)?;
    let generation:String=random[..16].iter().map(|b|format!("{b:02x}")).collect();
    let capability=Zeroizing::new(random[16..].iter().map(|b|format!("{b:02x}")).collect::<String>());
    Ok(OrdinaryLaunchIntent::parse(args,UnverifiedOwnerClaim{generation:Some(&generation),capability:Some(&capability)})?)
}
