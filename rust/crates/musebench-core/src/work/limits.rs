use serde_json::{json, Value};
pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_DEPTH: usize = 48;
pub const MAX_VALUES: usize = 250_000;
pub const MAX_ASSETS: usize = 256;
/// A flattened PowerPoint reference retains the source package alongside one
/// raster asset per visible slide.
pub const MAX_PPTX_REFERENCE_SLIDES: usize = MAX_ASSETS - 1;
pub const MAX_RASTER_DIMENSION: u32 = 12_000;
pub const MAX_RASTER_PIXELS: u64 = 24_000_000;
pub const MAX_ASSET_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_ARTBOARDS: usize = 100;
pub const MAX_NODES_PER_SURFACE: usize = 2000;
pub const MAX_NODES: usize = 10000;
pub const MAX_DIMENSION: f64 = 32768.;
pub const MAX_COORDINATE: f64 = 100000.;
pub const MAX_TEXT_LENGTH: usize = 100000;
pub const MAX_TITLE_LENGTH: usize = 240;
pub const MAX_ID_LENGTH: usize = 128;
pub const MAX_CHART_POINTS: usize = 1000;
pub const MAX_TABLE_COLUMNS: usize = 100;
pub const MAX_TABLE_ROWS: usize = 1000;

pub fn export(name: &str) -> Option<Value> {
    Some(match name {
        "WORK_LIMITS" => {
            json!({"maxDocumentBytes":MAX_DOCUMENT_BYTES,"maxDepth":MAX_DEPTH,"maxValues":MAX_VALUES,"maxAssets":MAX_ASSETS,"maxAssetBytes":MAX_ASSET_BYTES,"maxArtboards":MAX_ARTBOARDS,"maxNodesPerSurface":MAX_NODES_PER_SURFACE,"maxNodes":MAX_NODES,"maxDimension":MAX_DIMENSION,"maxCoordinate":MAX_COORDINATE,"maxTextLength":MAX_TEXT_LENGTH,"maxTitleLength":MAX_TITLE_LENGTH,"maxIdLength":MAX_ID_LENGTH,"maxChartPoints":MAX_CHART_POINTS,"maxTableColumns":MAX_TABLE_COLUMNS,"maxTableRows":MAX_TABLE_ROWS})
        }
        "WORK_ASSET_LIMITS" => {
            json!({"maxFileBytes":25*1024*1024,"maxPixels":MAX_RASTER_PIXELS,"maxDimension":MAX_RASTER_DIMENSION,"maxFilesPerImport":32,"maxAssetsPerItem":256,"maxImportBytes":100*1024*1024,"thumbnailSize":256})
        }
        "WORK_SLIDES_LIMITS" => {
            json!({"minDimension":72,"maxDimension":10000,"maxSlides":500,"maxNotesLength":100000})
        }
        "WORK_VIDEO_LIMITS" => {
            json!({"maxTicks":2_147_483_647,"minDimension":16,"maxDimension":8192,"maxTimebase":1000000,"maxTracks":64,"maxClips":10000,"maxCaptions":10000,"maxStoryboardScenes":1000})
        }
        "WORK_MOTION_LIMITS" => {
            json!({"minDimension":16,"maxDimension":7680,"timebase":1000,"maxDurationTicks":120000,"maxFps":60,"maxScenes":120,"maxTracksPerScene":3000,"maxKeyframesPerTrack":2000,"maxDataBytes":8*1024*1024})
        }
        "WORK_DOCUMENT_LIMITS" => {
            json!({"minDimension":144,"maxDimension":2400,"maxMargin":600,"minContentDimension":72,"maxBlocks":5000,"maxRuns":10000,"maxListItems":2000,"maxTableColumns":30,"maxTableRows":2000,"maxDataBytes":8*1024*1024})
        }
        _ => return None,
    })
}
