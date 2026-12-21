//! Bounds and source selection for the ordinary saved-video export timeline.
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Quality {
    Draft,
    #[default]
    Balanced,
    High,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn video(timebase: u64, duration: u64) -> Value {
        json!({"version": 2, "kind": "video", "data": {
            "timebase": timebase, "width": 1280, "height": 720,
            "tracks": [{"clips": [{"kind": "text", "start": 0, "duration": duration}]}],
            "captions": []
        }})
    }

    #[test]
    fn large_clock_and_duration_do_not_overflow_frame_count() {
        let doc = video(u64::MAX / 2, u64::MAX);
        let plan = Plan::from_saved(&doc, &VideoOptions::default(), 1280, 720, 30).unwrap();
        assert_eq!(plan.count, 61);
    }

    #[test]
    fn range_limit_still_rejects_more_than_two_hours() {
        let doc = video(1_000_000_000_000_000, 7_200_000_000_000_000_001);
        assert!(Plan::from_saved(&doc, &VideoOptions::default(), 1280, 720, 30).is_err());
    }

    #[test]
    fn overflowing_clip_extent_is_rejected() {
        let mut doc = video(1, 1);
        doc["data"]["tracks"][0]["clips"][0]["start"] = json!(u64::MAX);
        assert!(Plan::from_saved(&doc, &VideoOptions::default(), 1280, 720, 30).is_err());
    }
}
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct VideoOptions {
    pub start_tick: Option<u64>,
    pub end_tick: Option<u64>,
    pub quality: Quality,
    pub omit_captions: bool,
}
pub struct Plan<'a> {
    pub start: u64,
    pub end: u64,
    pub timebase: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub project_width: u32,
    pub project_height: u32,
    pub count: usize,
    pub quality: Quality,
    pub clips: Vec<&'a Value>,
    pub captions: Vec<&'a Value>,
    pub asset_ids: BTreeSet<&'a str>,
}
impl<'a> Plan<'a> {
    /// Audio-only local preview. Visual placeholders do not prevent listening to saved sound.
    pub fn audio_preview(doc:&'a Value,start:u64,end:u64)->Result<Self,&'static str>{
        if doc["version"]!=2||doc["kind"]!="video"{return Err("A saved video project is required");}
        let data=&doc["data"];let timebase=data["timebase"].as_u64().filter(|n|*n>0).ok_or("Invalid saved audio clock")?;
        let tracks=data["tracks"].as_array().ok_or("Missing saved audio tracks")?;
        let extent=tracks.iter().flat_map(|t|t["clips"].as_array().into_iter().flatten()).filter_map(|c|c["start"].as_u64()?.checked_add(c["duration"].as_u64()?)).chain(data["captions"].as_array().into_iter().flatten().filter_map(|c|c["end"].as_u64())).max().unwrap_or(0);
        if start>=end||end>extent||end-start>timebase.saturating_mul(7200){return Err("Choose an audio preview range within the saved timeline, up to two hours");}
        let mut clips=Vec::new();let mut asset_ids=BTreeSet::new();
        for t in tracks{
            if t["muted"]==true||t["gain"].as_f64().unwrap_or(0.)<=0.{continue;}
            for c in t["clips"].as_array().ok_or("Missing saved clips")?{
                if !matches!(c["kind"].as_str(),Some("audio"|"video"))||c["audio"]["muted"]==true||c["audio"]["gain"].as_f64().unwrap_or(0.)<=0.{continue;}
                let a=c["start"].as_u64().ok_or("Invalid clip start")?;let b=a.checked_add(c["duration"].as_u64().ok_or("Invalid clip duration")?).ok_or("Invalid clip extent")?;
                if a>=end||b<=start{continue;}
                if clips.len()>=256{return Err("Audio preview supports up to 256 audible clips in a range");}
                asset_ids.insert(c["assetId"].as_str().ok_or("Missing saved audio source")?);clips.push(c);
            }
        }
        Ok(Self{start,end,timebase,width:1280,height:720,fps:30,project_width:1280,project_height:720,count:0,quality:Quality::Balanced,clips,captions:vec![],asset_ids})
    }

    /// Fit a visual-only snapshot to the original project geometry and load only active visual sources.
    pub fn single_frame(doc:&'a Value,tick:u64)->Result<Self,&'static str>{
        Self::playback(doc,tick,tick.checked_add(1).ok_or("Invalid preview tick")?)
    }
    /// One immutable visual plan for a sequential playback session, at preview geometry.
    pub fn playback(doc:&'a Value,start:u64,end:u64)->Result<Self,&'static str>{
        let mut plan=Self::build(doc,&VideoOptions{start_tick:Some(start),end_tick:Some(end),..Default::default()},1280,720,30,true)?;
        let (w,h)=(plan.project_width,plan.project_height);
        if w==0||h==0{return Err("Invalid saved canvas dimensions");}
        let scale=(960. / f64::from(w)).min(640. / f64::from(h)).min(1.);
        plan.width=(f64::from(w)*scale).round().max(1.) as u32;
        plan.height=(f64::from(h)*scale).round().max(1.) as u32;
        plan.clips.retain(|c|c["kind"]!="audio");
        plan.asset_ids=plan.clips.iter()
            .filter(|c| matches!(c["kind"].as_str(),Some("video"|"image")))
            .filter_map(|c|c["assetId"].as_str()).collect();
        Ok(plan)
    }
    /// Accept only a revision already validated by the Work document reader.
    pub fn from_saved(
        doc: &'a Value,
        opts: &VideoOptions,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, &'static str> {
        Self::build(doc, opts, width, height, fps, false)
    }
    fn build(
        doc: &'a Value,
        opts: &VideoOptions,
        width: u32,
        height: u32,
        fps: u32,
        preview: bool,
    ) -> Result<Self, &'static str> {
        if doc["version"] != 2 || doc["kind"] != "video" {
            return Err("A saved video project is required");
        }
        if ![24, 30].contains(&fps) {
            return Err("Choose 24 or 30 video frames per second");
        }
        if ![
            (1280, 720),
            (1920, 1080),
            (720, 1280),
            (1080, 1920),
            (720, 720),
            (1080, 1080),
        ]
        .contains(&(width, height))
        {
            return Err("Choose a 720p or 1080p landscape, portrait or square video");
        }
        let data = &doc["data"];
        let u = |value: &Value| {
            value
                .as_u64()
                .or_else(|| {
                    value
                        .as_f64()
                        .filter(|v| v.fract() == 0. && *v >= 0.)
                        .map(|v| v as u64)
                })
                .ok_or("Invalid saved video timing")
        };
        let tracks = data["tracks"]
            .as_array()
            .ok_or("Missing saved video tracks")?;
        let cues = data["captions"]
            .as_array()
            .ok_or("Missing saved captions")?;
        let mut extent = 0;
        for cue in cues {
            extent = extent.max(u(&cue["end"])?);
        }
        for track in tracks {
            for clip in track["clips"]
                .as_array()
                .ok_or("Missing saved video clips")?
            {
                extent = extent.max(
                    u(&clip["start"])?
                        .checked_add(u(&clip["duration"])?)
                        .ok_or("Invalid saved clip length")?,
                );
            }
        }
        let timebase = u(&data["timebase"])?;
        let (start, end) = (
            opts.start_tick.unwrap_or(0),
            opts.end_tick.unwrap_or(extent),
        );
        if start >= end || end > extent || timebase == 0 || (end - start) > timebase.saturating_mul(7200) {
            return Err("Choose a nonempty range within the saved timeline, up to two hours");
        }
        let selected = |a: u64, b: u64| a < end && b > start;
        let captions: Vec<_> = if opts.omit_captions {
            vec![]
        } else {
            cues.iter()
                .filter(|c| {
                    selected(
                        u(&c["start"]).unwrap_or_default(),
                        u(&c["end"]).unwrap_or_default(),
                    )
                })
                .collect()
        };
        let mut clips = Vec::new();
        let mut asset_ids = BTreeSet::new();
        for track in tracks {
            if track["muted"] == true {
                continue;
            }
            for clip in track["clips"]
                .as_array()
                .ok_or("Missing saved video clips")?
            {
                let offset = u(&clip["start"])?;
                if !selected(offset, offset + u(&clip["duration"])?) {
                    continue;
                }
                let card = clip["kind"] == "placeholder";
                if card && !preview {
                    return Err("Replace storyboard placeholders before exporting");
                }
                if !card && !matches!(
                    clip["kind"].as_str(),
                    Some("video" | "audio" | "image" | "text")
                ) {
                    return Err("Choose a range of managed video, image and audio clips");
                }
                if clips.len() == 256 {
                    return Err("Choose a range of up to 256 video clips");
                }
                clips.push(clip);
                if card {
                    // An unlinked storyboard reference is a label, never a source to read.
                    continue;
                }
                if let Some(id) = clip["assetId"].as_str() {
                    asset_ids.insert(id);
                } else if clip["kind"] != "text" {
                    return Err("Missing original media ID");
                }
            }
        }
        // Calculate in a wider type: a valid two-hour range can still overflow
        // u64 when its saved clock has a large number of ticks per second.
        let count = (u128::from(end - start) * u128::from(fps))
            .div_ceil(u128::from(timebase)) as usize;
        Ok(Self {
            start,
            end,
            timebase,
            width,
            height,
            fps,
            project_width: u(&data["width"])? as u32,
            project_height: u(&data["height"])? as u32,
            count,
            quality: opts.quality,
            clips,
            captions,
            asset_ids,
        })
    }
}
