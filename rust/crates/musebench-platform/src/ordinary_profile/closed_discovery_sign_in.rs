// Metadata reads are a separate, private UI operation. A model cannot
// supply the endpoint, pick an issuer, authorize a redirect or start login.
use crate::process::discovery_oauth_flow as oauth_flow;

#[derive(Clone)]
pub struct DiscoverySignIn(Arc<SignInReview>);
struct SignInReview {
    row: DiscoveryRow,
    endpoint: String,
    choices: Vec<String>,
    stage: MetadataStage,
    expires: Instant,
    started: Option<Instant>,
    consumed: std::sync::atomic::AtomicBool,
}
enum MetadataStage {
    Resource(oauth_flow::ResourceRequest),
    Issuer(oauth_flow::Resource, Vec<String>),
    Reviewed(oauth_flow::Review),
}
impl DiscoverySignIn {
    pub fn endpoint(&self) -> &str {
        &self.0.endpoint
    }
    pub fn destinations(&self) -> &[String] {
        &self.0.choices
    }
    pub fn resource(&self) -> Option<&str> {
        match &self.0.stage {
            MetadataStage::Resource(_) => None,
            MetadataStage::Issuer(resource, _) => Some(resource.resource()),
            MetadataStage::Reviewed(review) => Some(review.resource()),
        }
    }
    pub fn scopes(&self) -> &[String] {
        match &self.0.stage {
            MetadataStage::Resource(_) => &[],
            MetadataStage::Issuer(resource, _) => resource.scopes(),
            MetadataStage::Reviewed(review) => review.scopes(),
        }
    }
    fn reviewed(&self) -> Option<&oauth_flow::Review> {
        match &self.0.stage {
            MetadataStage::Reviewed(review) => Some(review),
            _ => None,
        }
    }
    pub fn issuer(&self) -> Option<&str> {
        self.reviewed().map(|v| v.issuer())
    }
    pub fn authorization_endpoint(&self) -> Option<&str> {
        self.reviewed().map(|v| v.authorization_endpoint())
    }
    pub fn can_probe(&self) -> bool {
        self.0.started.is_none()
            && matches!(&self.0.stage, MetadataStage::Resource(_))
            && !self.0.consumed.load(std::sync::atomic::Ordering::Acquire)
            && Instant::now() < self.0.expires
    }
    pub fn supports_refresh(&self) -> bool {
        self.reviewed()
            .is_some_and(|review| review.supports_refresh())
    }
    pub fn registration_endpoint(&self) -> Option<&str> {
        self.reviewed()?.registration_endpoint()
    }
    pub fn token_endpoint(&self) -> Option<&str> {
        self.reviewed().map(|v| v.token_endpoint())
    }
}
impl SavedCustomize {
    pub fn review_discovery_sign_in(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
    ) -> Result<DiscoverySignIn> {
        let endpoint = self.verify_discovery_endpoint(shown, until)?;
        let request = oauth_flow::ResourceRequest::new(&endpoint, None).map_err(|_| Unsupported)?;
        let choices = request.destinations().to_vec();
        if choices.is_empty() || choices.len() > 12 {
            return Err(Unsupported);
        }
        Ok(DiscoverySignIn(Arc::new(SignInReview {
            endpoint,
            row: shown.clone(),
            choices,
            stage: MetadataStage::Resource(request),
            expires: Instant::now() + std::time::Duration::from_secs(300),
            started: None,
            consumed: std::sync::atomic::AtomicBool::new(false),
        })))
    }
    pub fn probe_discovery_sign_in(
        &self,
        shown: &DiscoveryRow,
        prior: &DiscoverySignIn,
        until: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<DiscoverySignIn> {
        let previous = &prior.0;
        if &previous.row != shown || !active() || !prior.can_probe() {
            return Err(Stale);
        }
        let started = Instant::now();
        let until = until
            .min(previous.expires)
            .min(started + std::time::Duration::from_secs(30));
        self.with_remote_review(shown, until, |endpoint, _, _, current| {
            let live = || active() && Instant::now() < until && current();
            if endpoint != previous.endpoint
                || !live()
                || previous
                    .consumed
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
            {
                return Err(Stale);
            }
            let challenge = crate::process::discovery_https::challenge(endpoint, until, &live)
                .map_err(|_| Unsupported)?;
            let request = oauth_flow::ResourceRequest::new(endpoint, Some(challenge.as_str()))
                .map_err(|_| Unsupported)?;
            let choices = request.destinations().to_vec();
            if !live() || choices.is_empty() || choices.len() > 12 {
                return Err(Stale);
            }
            Ok(DiscoverySignIn(Arc::new(SignInReview {
                endpoint: endpoint.to_owned(),
                row: shown.clone(),
                choices,
                stage: MetadataStage::Resource(request),
                expires: previous.expires,
                started: Some(started),
                consumed: std::sync::atomic::AtomicBool::new(false),
            })))
        })
    }
    pub fn read_discovery_metadata(
        &self,
        shown: &DiscoveryRow,
        prior: &DiscoverySignIn,
        index: usize,
        until: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<DiscoverySignIn> {
        let previous = &prior.0;
        let address = previous.choices.get(index).ok_or(Stale)?;
        if &previous.row != shown || !active() || Instant::now() >= previous.expires {
            return Err(Stale);
        }
        let started = previous.started.unwrap_or_else(Instant::now);
        let until = until
            .min(previous.expires)
            .min(started + std::time::Duration::from_secs(30));
        self.with_remote_review(shown, until, |endpoint, _, _, current| {
            let live = || active() && Instant::now() < until && current();
            if endpoint != previous.endpoint
                || !live()
                || previous
                    .consumed
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
            {
                return Err(Stale);
            }
            // At most two 128 KiB documents. Each click approves exactly
            // one GET, with no automatic fallback to another destination.
            let bytes = crate::process::discovery_https::metadata(address, until, &live)
                .map_err(|_| Unsupported)?;
            let mut choices = Vec::new();
            let stage = match &previous.stage {
                MetadataStage::Resource(request) => {
                    let resource = request.parse(address, &bytes).map_err(|_| Unsupported)?;
                    let mut issuers = Vec::new();
                    for issuer in resource.issuers() {
                        for url in resource
                            .issuer_destinations(issuer)
                            .map_err(|_| Unsupported)?
                        {
                            if choices.len() >= 48 || choices.contains(&url) {
                                return Err(Unsupported);
                            }
                            choices.push(url);
                            issuers.push(issuer.to_owned());
                        }
                    }
                    if choices.is_empty() {
                        return Err(Unsupported);
                    }
                    MetadataStage::Issuer(resource, issuers)
                }
                MetadataStage::Issuer(resource, issuers) => {
                    let issuer = issuers.get(index).ok_or(Stale)?;
                    let review = resource
                        .parse_issuer(issuer, address, &bytes)
                        .map_err(|_| Unsupported)?;
                    if review.endpoint() != endpoint || review.issuer() != issuer {
                        return Err(Stale);
                    }
                    MetadataStage::Reviewed(review)
                }
                MetadataStage::Reviewed(_) => return Err(Stale),
            };
            if !live() {
                return Err(Stale);
            }
            Ok(DiscoverySignIn(Arc::new(SignInReview {
                endpoint: previous.endpoint.clone(),
                row: shown.clone(),
                choices,
                stage,
                expires: previous.expires,
                started: Some(started),
                consumed: std::sync::atomic::AtomicBool::new(false),
            })))
        })
    }
}
