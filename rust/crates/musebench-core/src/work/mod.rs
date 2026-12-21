//! Portable Work data domain. No filesystem, process, provider, clock, or randomness access.
pub mod artboard_export;
pub mod artboard_settings;
pub mod artboard_pdf;
pub mod slide_export;
pub mod slide_presenter;
pub mod blocks;
pub mod word_layout;
pub mod brands;
pub mod brand_editor;
pub mod captions;
pub mod transcription;
pub mod compat;
pub mod context;
pub mod creative_edit;
pub mod creative_preview;
pub mod document;
pub mod document_preview;
pub mod document_print;
pub mod document_edit;
pub mod document_journal;
pub mod document_create;
pub mod office_conversion_report;
pub mod slide_layout;
pub mod saved_library;
pub mod source_transfer;
pub mod project_conversion;
pub mod error;
pub mod image;
pub mod json;
pub mod legacy_artifact;
pub mod legacy_artifact_methods;
pub mod legacy_editable;
pub mod legacy_project_conversion;
pub mod templates;
pub mod business;
pub mod legacy_output;
pub mod legacy_export;
pub mod legacy_artifact_site;
pub mod limits;
pub mod motion;
pub mod scene;
pub mod slides;
pub mod video;
pub mod video_export;
pub mod waveform;
pub use compat::{read_work_document_value, WorkCompatibility};
pub use context::{ValidationContext, WorkContext};
pub use document::{
    apply_work_operations, create_work_document, validate_work_asset_origin, validate_work_document,
};
pub use error::WorkError;
pub use scene::{validate_design_data, validate_scene_nodes};
use serde_json::Value;

pub fn call(
    module: &str,
    export: &str,
    args: &[Value],
    context: &mut WorkContext,
    compatibility: &mut dyn WorkCompatibility,
) -> Result<Value, WorkError> {
    match (module, export) {
        ("work-operations", "applyWorkOperations") => {
            let value = args.first().ok_or_else(|| {
                WorkError::document("document", "expected serializable JSON", None)
            })?;
            document::apply_work_operations(value, args.get(1).unwrap_or(&Value::Null))
        }
        (
            "work-motion-schema",
            "MOTION_PROPERTIES" | "MOTION_EASINGS" | "createMotionData" | "validateMotionData",
        )
        | (
            "work-motion-operations",
            "applyMotionOperation"
            | "interpolateMotionTrack"
            | "sampleMotionScene"
            | "motionFrameTimes"
            | "convertToMotionData"
            | "createMotionDocumentFromSource",
        ) => motion::call(export, args, context),
        (
            "work-video-schema",
            "validateVideoData"
            | "validateVideoCaptions"
            | "validateVideoStoryboard"
            | "createDefaultVideoData",
        )
        | (
            "work-video-operations",
            "createVideoClip"
            | "videoDuration"
            | "frameTick"
            | "snapTick"
            | "audioGainAtTick"
            | "sampleVideoAtTick"
            | "applyVideoOperation",
        ) => video::call(export, args, context),
        (
            "work-caption-operations",
            "DEFAULT_CAPTION_STYLE"
            | "wrapCaptionText"
            | "createCaption"
            | "importSubtitles"
            | "exportSubtitles"
            | "subtitleExportWarnings"
            | "applyCaptionOperation",
        ) => captions::call(export, args, context),
        ("work-documents", "readWorkDocumentValue") => {
            let value = args.first().unwrap_or(&Value::Null);
            compat::read_work_document_value(value, compatibility)
        }
        ("work-artifacts", "validateArtifact") => legacy_artifact::validate_artifact(args.first().unwrap_or(&Value::Null)),
        ("work-artifacts", "artifactMarkdown"|"artifactCsv")=>{
            let saved=legacy_artifact::Artifact::from_value(args.first().unwrap_or(&Value::Null))?;
            Ok(Value::String(if export=="artifactMarkdown"{legacy_export::markdown(&saved)}else{legacy_export::csv(&saved)}))
        }
        ("work-slide-operations", "convertLegacySlides") => legacy_editable::presentation(args.first().unwrap_or(&Value::Null), context),
        ("work-legacy-document", "convertLegacyDocumentData") => legacy_editable::document(args.first().unwrap_or(&Value::Null), args.get(1), context),
        ("work-artifacts", "renderArtifactHtml") => legacy_artifact_methods::html(args,context).map(Value::String),
        ("work-artifacts", "demoArtifact") => legacy_artifact_methods::demo(args.first().unwrap_or(&Value::Null), args.get(1)),
        ("work-artifacts", "artifactPrompt") => legacy_artifact_methods::prompt(args.first()).map(Value::String),
        ("work-slides-schema", "validateSlidesData" | "slideLayout" | "createSlidesData")
        | ("work-slide-operations", "applySlideOperation") => slides::call(export, args, context),
        ("work-document-schema", "validateDocumentData" | "createDocumentData")
        | (
            "work-document-blocks",
            "DOCUMENT_PAGE_PRESETS"
            | "createDocumentData"
            | "validateDocumentData"
            | "paginateDocument"
            | "renderRunsHtml" | "renderDocumentHtml"
            | "blockText"
            | "applyDocumentOperation"
            | "sliceRuns",
        ) => blocks::call(export, args, context),
        ("work-scene-operations", name) => scene::call(name, args, context),
        ("work-image-operations", name) => image::call(name, args),
        ("work-documents", "validateSceneNodes" | "validateDesignData") => {
            scene::call_validator(export, args)
        }
        (
            "work-documents",
            "createWorkDocument" | "createDesignDocument" | "createImageDocument",
        ) => match export {
            "createDesignDocument" => {
                document::create_work_document("design", args.first(), context)
            }
            "createImageDocument" => document::create_work_document("image", args.first(), context),
            _ => document::create_work_document_value(args.first(), args.get(1), context),
        },
        ("work-documents", "validateWorkDocument" | "validateWorkAssetOrigin") => {
            let value = args.first().ok_or_else(|| {
                WorkError::document("document", "expected serializable JSON", None)
            })?;
            if export == "validateWorkDocument" {
                document::validate_work_document(value)
            } else {
                document::origin_with_path_argument(value, args.get(1))
            }
        }
        ("work-limits", name) => {
            limits::export(name).ok_or_else(|| WorkError::unsupported(module, export))
        }
        _ => {
            let _ = args;
            Err(WorkError::unsupported(module, export))
        }
    }
}

pub fn envelope(result: Result<Value, WorkError>, context: &WorkContext) -> Value {
    match result {
        Ok(value) => serde_json::json!({"ok":true,"value":value,"idsConsumed":context.next_id}),
        Err(error) => serde_json::json!({"ok":false,"error":error,"idsConsumed":context.next_id}),
    }
}
