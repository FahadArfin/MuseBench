//! A displayed source belongs to exactly one approval. Only the gateway's
//! checked catalog may carry over between requests on this live connection.
use super::DiscoveryRequest;
use crate::ordinary_profile::{DiscoveryGrant, DiscoveryRow, OrdinaryProfile, SavedCustomize};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Weak,
    },
    time::Instant,
};

type Checked<T> = Result<T, &'static str>;
const CLOSED: &str = "Discovery request expired or the reviewed source changed.";
const INVALID: &str = "Search the reviewed source before requesting a call.";
const FAILED: &str = "The reviewed tool operation could not complete.";
type Identity = Weak<dyn Send + Sync>;

struct Review {
    request: Identity,
    connection: Identity,
    profile: Weak<OrdinaryProfile>,
    row: DiscoveryRow,
    command: String,
    arguments: crate::ordinary_profile::DiscoveryStartup,
    headers: Value,
    cwd: String,
    digest: String,
    grant: Option<DiscoveryGrant>,
    endpoint: Option<String>,
}
struct Catalog {
    search: Value,
    result: Value,
}
#[derive(Clone)]
pub struct DiscoverySource {
    pub name: String,
    pub command: String,
    pub cwd: String,
    pub sha256: String,
    pub endpoint: Option<String>,
    review: Arc<Review>,
    catalog: Option<Arc<Catalog>>,
}
impl DiscoverySource {
    /// The reviewed process arguments are distinct from model tool parameters.
    pub fn program_startup(&self) -> &crate::ordinary_profile::DiscoveryStartup { &self.review.arguments }

    pub fn reviewed_headers(&self) -> &Value { &self.review.headers }

    pub fn signed_in_issuer(&self) -> Option<&str> {
        self.review.grant.as_ref().map(DiscoveryGrant::issuer)
    }
    pub fn signed_in_scopes(&self) -> &[String] {
        self.review
            .grant
            .as_ref()
            .map(DiscoveryGrant::scopes)
            .unwrap_or_default()
    }
    fn matches_display(&self) -> bool {
        self.name == self.review.row.name
            && self.command == self.review.command
            && self.cwd == self.review.cwd
            && self.sha256 == self.review.digest
            && self.endpoint == self.review.endpoint
    }
    fn accepts(&self, request: &DiscoveryRequest, profile: &Arc<OrdinaryProfile>) -> bool {
        if !self.matches_display()
            || !Weak::ptr_eq(&self.review.connection, &request.connection_identity())
            || !Weak::ptr_eq(&self.review.profile, &Arc::downgrade(profile))
        {
            return false;
        }
        let Some(catalog) = &self.catalog else {
            return false;
        };
        let row = &catalog.result["sources"][0];
        let args = &request.action().args;
        row["sourceId"] == args["sourceId"]
            && row["catalogRevision"] == args["catalogRevision"]
            && row["tools"].as_array().is_some_and(|tools| {
                tools.iter().any(|t| {
                    t["name"] == args["tool"]
                        && musebench_core::tool_discovery::validate_discovery_arguments(
                            &t["inputSchema"],
                            &args["arguments"],
                        )
                })
            })
    }
}

impl DiscoveryRequest {
    /// Only on explicit foreground inspection. Endpoints and commands come from previously
    /// approved disabled profile definitions, never from the model.
    pub fn review(
        &self,
        profile: Arc<OrdinaryProfile>,
        prior: Option<&DiscoverySource>,
        offset: usize,
        until: Instant,
        grant: Option<&DiscoveryGrant>,
    ) -> Checked<(Vec<DiscoverySource>, bool)> {
        let until = until.min(self.deadline());
        let check = || {
            if self.current() && Instant::now() < until {
                Ok(())
            } else {
                Err(CLOSED)
            }
        };
        check()?;
        let retained = if self.action().search {
            None
        } else {
            Some(prior.filter(|p| p.accepts(self, &profile)).ok_or(INVALID)?)
        };
        let owner = SavedCustomize::open(profile.clone(), self.project(), Some(self.task()), until)
            .map_err(|_| CLOSED)?;
        let report = owner.review_discovery(until).map_err(|_| CLOSED)?;
        if !offset.is_multiple_of(4) || (!self.action().search && offset != 0) {
            return Err(CLOSED);
        }
        let mut sources = Vec::new();
        let mut candidates = report
            .rows
            .into_iter()
            .filter(|r| {
                r.on_demand
                    .as_ref()
                    .is_some_and(|s| s.can_verify_executable() || s.can_review_remote())
                    && retained.is_none_or(|p| p.review.row.same_discovery_source(r))
            })
            .skip(offset);
        for row in candidates.by_ref().take(4) {
            check()?;
            let (digest, command, cwd, arguments, endpoint, headers) = if row.kind == "streamable-http" {
                let Ok((url, headers)) = owner.review_discovery_destination(&row, until) else {
                    // A selected source that cannot be reverified is stale.
                    // An unavailable search candidate can still be skipped.
                    if retained.is_some() { return Err(CLOSED); }
                    continue;
                };
                (String::new(), String::new(), String::new(), Default::default(), Some(url), headers)
            } else {
                let Ok((digest, Some((command, cwd, arguments)))) =
                    owner.verify_discovery_executable(&row, until)
                else {
                    if retained.is_some() { return Err(CLOSED); }
                    continue;
                };
                (digest, command, cwd, arguments, None, Value::Null)
            };
            if retained.is_some_and(|p| {
                p.sha256 != digest || p.program_startup() != &arguments || p.command != command || p.cwd != cwd || p.endpoint != endpoint || p.reviewed_headers() != &headers
            }) {
                return Err(CLOSED);
            }
            let matching = endpoint
                .as_deref()
                .and_then(|url| grant.filter(|g| g.matches(&profile, &row, url)));
            if let Some(prior) = retained {
                match (&prior.review.grant, matching) {
                    (None, None) => {}
                    (Some(a), Some(b)) if a.same(b) => {}
                    _ => return Err(INVALID),
                }
            }
            sources.push(DiscoverySource {
                name: row.name.clone(),
                command: command.clone(),
                cwd: cwd.clone(),
                sha256: digest.clone(),
                endpoint: endpoint.clone(),
                review: Arc::new(Review {
                    request: self.approval_identity(),
                    connection: self.connection_identity(),
                    profile: Arc::downgrade(&profile),
                    row,
                    command,
                    arguments,
                    headers,
                    cwd,
                    digest,
                    grant: matching.cloned(),
                    endpoint,
                }),
                catalog: retained.and_then(|p| p.catalog.clone()),
            });
        }
        check()?;
        Ok((sources, candidates.next().is_some()))
    }
    /// Consume exactly one reviewed request. The wire reply is generated
    /// here so UI clients cannot fabricate source results or authorize a retry.
    pub fn execute(
        self,
        profile: Arc<OrdinaryProfile>,
        mut source: DiscoverySource,
        cancel: &AtomicBool,
    ) -> Checked<DiscoverySource> {
        let outcome = (|| {
            let live = || self.current() && !cancel.load(Ordering::Acquire);
            if !live()
                || !source.matches_display()
                || !Weak::ptr_eq(&source.review.request, &self.approval_identity())
                || !Weak::ptr_eq(&source.review.profile, &Arc::downgrade(&profile))
            {
                return Err(CLOSED);
            }
            let job = self.action();
            let (search, call) = if job.search {
                (&job.args, None)
            } else {
                if !source.accepts(&self, &profile) {
                    return Err(INVALID);
                }
                (&source.catalog.as_ref().ok_or(INVALID)?.search, Some(job))
            };
            let owner =
                SavedCustomize::open(profile, self.project(), Some(self.task()), self.deadline())
                    .map_err(|_| CLOSED)?;
            let value = if let Some(endpoint) = source.review.endpoint.as_deref() {
                owner
                    .run_remote_discovery(
                        &source.review.row,
                        endpoint,
                        source.reviewed_headers(),
                        self.deadline(),
                        search,
                        call,
                        live,
                        || live() && self.mark_dispatch(),
                        source.review.grant.as_ref(),
                    )
                    .map_err(|_| FAILED)?
                    .map_err(|reason| match reason {
                        "DISCOVERY_AUTHORIZATION" | "DISCOVERY_REDIRECT" if job.search => reason,
                        _ => FAILED,
                    })?
            } else {
                owner
                    .run_discovery_job(
                        &source.review.row,
                        &source.review.digest,
                        source.program_startup(),
                        self.deadline(),
                        search,
                        call,
                        live,
                        || live() && self.mark_dispatch(),
                    )
                    .map_err(|_| FAILED)?
            };
            if !live() {
                return Err(CLOSED);
            }
            if job.search {
                source.catalog = Some(Arc::new(Catalog {
                    search: job.args.clone(),
                    result: value.clone(),
                }));
            }
            Ok(value)
        })();
        let status = match &outcome {
            Ok(value) if value["outcome"] != "unknown" => Ok(source),
            Err(reason) => Err(*reason),
            _ => Err(FAILED),
        };
        self.respond(outcome);
        status
    }
}
