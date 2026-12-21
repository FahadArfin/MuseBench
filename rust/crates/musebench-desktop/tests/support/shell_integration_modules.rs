// Shared real production dependencies for the native shell integration entries.
#[allow(dead_code)]
#[path = "../../src/fixture_startup_trace.rs"]
mod fixture_startup_trace;
#[allow(dead_code)]
#[path = "../../src/ordinary_http_range.rs"]
mod ordinary_http_range;
include!("../../src/ordinary_launch_intent.rs");
#[allow(dead_code)]
#[path = "../../src/continuation_measurement_runtime.rs"]
mod continuation_measurement_runtime;
#[allow(dead_code)]
#[path = "../../src/continuation_measurement_transport.rs"]
mod continuation_measurement_transport;
#[allow(dead_code)]
#[path = "../../src/continuation_measurement_input_handoff.rs"]
mod continuation_measurement_input_handoff;
#[allow(dead_code)]
#[path = "../../src/measurement_code_consumer.rs"]
mod measurement_code_consumer;
#[allow(dead_code)]
#[path = "../../src/measurement_work_consumer.rs"]
mod measurement_work_consumer;
#[allow(dead_code)]
#[path = "../../src/measurement_work_finance_preparation.rs"]
mod measurement_work_finance_preparation;
#[allow(dead_code)]
#[path = "../../src/measurement_runner_admission.rs"]
mod measurement_runner_admission;
#[allow(dead_code)]
#[path = "../../src/measurement_source_plan.rs"]
mod measurement_source_plan;
#[allow(dead_code)]
#[path = "../../src/measurement_source_owner.rs"]
mod measurement_source_owner;
#[allow(dead_code)]
#[path = "../../src/work_destination.rs"]
mod work_destination;
#[allow(dead_code)]
#[path = "../../src/work_assets.rs"]
mod work_assets;
#[allow(dead_code)]
#[path = "../../src/work_jobs.rs"]
mod work_jobs;
#[allow(dead_code)]
#[path = "../../src/work_export.rs"]
mod work_export;
#[allow(dead_code)]
#[path = "../../src/personal_runtime.rs"]
mod personal_runtime;
#[allow(dead_code)]
#[path = "../../src/personal.rs"]
mod personal;
#[allow(dead_code)]
#[path = "../../src/personal_scripts.rs"]
mod personal_scripts;
#[allow(dead_code)]
#[path = "../../src/measurement_root.rs"]
mod measurement_root;
pub(crate) use measurement_root::MeasurementRoot;
pub(crate) use measurement_root::{MeasurementPostGuiFixture,MeasurementRootFixture};
