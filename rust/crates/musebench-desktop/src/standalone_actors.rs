// Local actor primitives shared with the compatibility window.
use musebench_bridge::HostError;
use serde_json::{json, Value};
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

#[path = "ordinary_finance_columns.rs"]
mod finance_columns;
pub(crate) use finance_columns::FinanceColumns;
#[path = "ordinary_finance_mapping_fields.rs"]
pub(crate) mod finance_mapping_fields;
#[path = "ordinary_sites_actor.rs"]
mod ordinary_sites;
pub(crate) use ordinary_sites::{
    profile_site_list, valid_metadata as valid_site_metadata, LocalSitesActor, SitesHostingBundleTicket, SitesPreviewTicket, SitesTicket,
};
mod space_ticket {
    use super::*;
    include!("ordinary_spaces_ticket.rs");
}
pub(crate) use space_ticket::{native_error as native_spaces_error, SpacesTicket};
