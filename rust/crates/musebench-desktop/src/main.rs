// The portable workspace and continuation pilot have distinct compile-time entrypoints.
#[cfg(any(windows, test))]
mod ordinary_http_range;
#[cfg(windows)]
mod ordinary_message_text;
#[cfg(windows)]
mod ordinary_artifact_data;
#[cfg(windows)]
mod native_pdf_glyphs;
#[cfg(windows)]
mod native_pdf_text;
#[cfg(all(windows, not(feature = "standalone")))]
mod work_pdf_helper;
#[cfg(windows)]
mod work_pdf_render;
#[cfg(windows)]
mod work_pdf_layout;
#[cfg(windows)]
mod work_pdf_stream;
#[cfg(windows)]
mod work_docx;
#[cfg(windows)]
mod work_pptx;
#[cfg(windows)]
mod work_artboard_capture;
#[cfg(windows)]
mod work_document_export;
#[cfg(not(feature = "standalone"))]
mod accessibility;
#[cfg(not(feature = "standalone"))]
mod fixture_startup_trace;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod ordinary_code_actor;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod ordinary_code_view;
#[cfg(windows)]
mod ordinary_safe_markdown;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod ordinary_startup_view;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod muse_image_picker;
#[cfg(not(feature = "standalone"))]
mod ordinary_payload;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod ordinary_finance_chosen_csv;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod ordinary_appearance_choices;
mod capture_windows;
#[cfg(not(feature = "standalone"))]
mod app_control;
#[cfg(not(feature = "standalone"))]
mod benchmark;
#[cfg(not(feature = "standalone"))]
mod chat;
#[cfg(not(feature = "standalone"))]
mod chat_service;
#[cfg(not(feature = "standalone"))]
mod code_activity;
#[cfg(not(feature = "standalone"))]
mod code_context;
#[cfg(not(feature = "standalone"))]
mod code_platform;
#[cfg(not(feature = "standalone"))]
mod code_platform_ui;
#[cfg(not(feature = "standalone"))]
mod code_review;
#[cfg(not(feature = "standalone"))]
mod preview_viewer;
#[cfg(not(feature = "standalone"))]
mod code_service;
#[cfg(not(feature = "standalone"))]
mod code_workspace;
#[cfg(not(feature = "standalone"))]
mod composer;
#[cfg(not(feature = "standalone"))]
mod continuation_benchmark;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_code;
#[cfg(not(feature = "standalone"))]
mod measurement_code_consumer;
#[cfg(not(feature = "standalone"))]
mod measurement_work_consumer;
#[cfg(test)]
#[path = "../tests/continuation_measurement/code_input_gpui.rs"]
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_code_gpui_tests;
#[cfg(test)]
#[path = "../tests/continuation_measurement/code_input.rs"]
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_code_tests;
// These suites use the real binary module graph. Keeping them here avoids
// recompiling every native module in redundant standalone test harnesses.
#[cfg(test)]
#[path = "../tests/continuation_measurement/ledger_cases.rs"]
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_ledger_tests;
#[cfg(test)]
#[path = "../tests/continuation_measurement/runtime_cases.rs"]
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_runtime_tests;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_contract;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_editor_proof;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_finance;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_ledger;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_input_handoff;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_work;
#[cfg(test)]
#[path = "../tests/continuation_measurement_work/cases.rs"]
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_work_tests;
#[cfg(not(feature = "standalone"))]
mod continuation_shell;
#[cfg(not(feature = "standalone"))]
mod continuation_workloads;
#[cfg(not(feature = "standalone"))]
mod editor_runtime;
#[cfg(not(feature = "standalone"))]
mod editor_service;
#[cfg(not(feature = "standalone"))]
mod editor_view;
#[cfg(not(feature = "standalone"))]
mod finance;
#[cfg(not(feature = "standalone"))]
mod finance_files;
#[cfg(not(feature = "standalone"))]
mod finance_service;
#[cfg(not(feature = "standalone"))]
mod host_service;
#[cfg(not(feature = "standalone"))]
mod native_code_readback;
#[cfg(not(feature = "standalone"))]
mod native_feedback;
#[cfg(not(feature = "standalone"))]
mod native_file_io;
#[cfg(not(feature = "standalone"))]
mod native_file_name;
#[cfg(not(feature = "standalone"))]
mod native_file_service;
#[cfg(not(feature = "standalone"))]
mod native_finance_preparation;
#[cfg(not(feature = "standalone"))]
mod native_platform_scope;
#[cfg(test)]
#[cfg(not(feature = "standalone"))]
mod native_secure_input;
#[cfg(not(feature = "standalone"))]
mod native_tools;
#[cfg(not(feature = "standalone"))]
mod native_work_golden;
#[cfg(not(feature = "standalone"))]
mod native_work_golden_args;
#[cfg(not(feature = "standalone"))]
mod native_work_golden_observer;
#[cfg(not(feature = "standalone"))]
mod personal;
#[cfg(not(feature = "standalone"))]
mod personal_runtime;
#[cfg(not(feature = "standalone"))]
mod personal_scripts;
#[cfg(not(feature = "standalone"))]
mod personal_service;
#[cfg(not(feature = "standalone"))]
mod platform_host;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod platform_probe;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod platform_runtime;
#[cfg(not(feature = "standalone"))]
mod projects;
#[cfg(not(feature = "standalone"))]
mod prompt_queue;
#[cfg(not(feature = "standalone"))]
mod retained_services;
#[cfg(not(feature = "standalone"))]
mod retained_services_service;
#[cfg(not(feature = "standalone"))]
mod retained_site_preview;
#[cfg(not(feature = "standalone"))]
mod runtime_controls;
#[cfg(not(feature = "standalone"))]
mod schedules;
#[cfg(not(feature = "standalone"))]
mod schedules_service;
#[cfg(not(feature = "standalone"))]
mod semantics;
#[cfg(not(feature = "standalone"))]
mod session_activity;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod ordinary_profile_chooser;
#[cfg(not(feature = "standalone"))]
mod settings;
#[cfg(not(feature = "standalone"))]
mod settings_destination;
#[cfg(not(feature = "standalone"))]
mod settings_service;
#[cfg(not(feature = "standalone"))]
mod shared_budget;
#[cfg(not(feature = "standalone"))]
mod shell;
#[cfg(not(feature = "standalone"))]
mod webview;
#[cfg(not(feature = "standalone"))]
mod work;
#[cfg(not(feature = "standalone"))]
mod work_assets;
#[cfg(windows)]
#[cfg(not(feature = "standalone"))]
mod work_destination;
#[cfg(not(feature = "standalone"))]
mod work_export;
#[cfg(not(feature = "standalone"))]
mod work_files;
#[cfg(not(feature = "standalone"))]
mod work_jobs;
#[cfg(not(feature = "standalone"))]
mod work_service;

#[cfg(not(feature = "standalone"))]
use gpui_kit::*;
#[cfg(not(feature = "standalone"))]
use musebench_platform::artifact::{validate_launch, LaunchValidation};
#[cfg(not(feature = "standalone"))]
use musebench_platform::profile::{required_data_dir, required_fixture_root, PilotProfile};
#[cfg(not(feature = "standalone"))]
use std::{path::PathBuf, sync::Arc};

#[cfg(not(feature = "standalone"))]
const PILOT_ID: &str = "local.musebench.rust-pilot";

#[cfg(not(feature = "standalone"))]
mod measurement_root;
#[cfg(not(feature = "standalone"))]
mod measurement_source_plan;
#[cfg(not(feature = "standalone"))]
mod measurement_source_owner;
#[cfg(not(feature = "standalone"))]
mod measurement_runner_admission;
#[cfg(not(feature = "standalone"))]
mod measurement_work_finance_preparation;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_runtime;
#[cfg(not(feature = "standalone"))]
mod continuation_measurement_transport;

// Ordinary Windows workspace. Compatibility controllers, fixture dispatch and
// editor/personal script injection are outside this compiled module graph.
#[cfg(all(windows, feature = "standalone"))]
use gpui_kit::*;
#[cfg(all(windows, feature = "standalone"))]
use std::error::Error;

#[path = "direct_button_activation.rs"]
#[cfg(all(windows, feature = "standalone"))]
mod accessibility;
#[cfg(all(windows, feature = "standalone"))]
mod muse_image_picker;
#[cfg(all(windows, feature = "standalone"))]
mod native_file_io;
#[cfg(all(windows, feature = "standalone"))]
mod native_file_name;
#[cfg(all(windows, feature = "standalone"))]
mod native_control_stdio;
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_appearance_choices;
#[path = "standalone_actors.rs"]
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_code_actor;
#[path = "standalone_views.rs"]
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_code_view;
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_finance_chosen_csv;
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_payload;
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_profile_chooser;
#[cfg(windows)]
mod ordinary_vite_owner;
#[cfg(windows)]
mod retained_vite_preview;
#[cfg(all(windows, feature = "standalone"))]
mod ordinary_startup_view;
#[cfg(all(windows, feature = "standalone"))]
mod platform_runtime;
#[cfg(all(windows, feature = "standalone"))]
mod retained_site_preview;
#[path = "ordinary_theme.rs"]
#[cfg(all(windows, feature = "standalone"))]
mod settings_destination;
#[path = "browser_storage.rs"]
#[cfg(all(windows, feature = "standalone"))]
mod webview;

#[cfg(all(windows, feature = "standalone"))]
const PILOT_ID: &str = "local.musebench.rust-pilot";


#[cfg(not(feature = "standalone"))]
include!("hybrid_entry.rs");
#[cfg(all(windows, feature = "standalone"))]
include!("standalone_entry.rs");
#[cfg(windows)]
include!("ordinary_entry.rs");
#[cfg(all(not(windows), feature = "standalone"))]
compile_error!("The standalone desktop is a native Windows application.");

#[cfg(not(feature = "standalone"))]
fn public_web_helper() -> bool {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|argument| argument == "--native-public-web-stdio") {
        if arguments.next().is_some() || musebench_public_web::run_stdio().is_err() {
            std::process::exit(2);
        }
        return true;
    }
    false
}
