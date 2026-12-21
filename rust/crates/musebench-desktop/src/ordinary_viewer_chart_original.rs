use super::super::super::super::{Content, Deadline, Snapshot};
use super::super::Object;
use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

#[::core::prelude::v1::test]
#[ignore = "requires original headless renderer pixels and independent Office projections"]
fn original_office_chart_frames() {
    let dir = PathBuf::from(std::env::var_os("MUSEBENCH_CHART_FIXTURE").unwrap());
    let original: Value =
        serde_json::from_slice(&std::fs::read(dir.join("original.json")).unwrap()).unwrap();
    let open = |name: &str| {
        let doc = Snapshot::from_held(
            File::open(dir.join(name)).unwrap(),
            &Deadline::new(Arc::new(AtomicBool::new(true))),
        )
        .unwrap();
        let Content::Office(o) = doc.content else {
            panic!("expected office document")
        };
        o
    };
    let mut chart_count = 0;
    let mut compared_bars = 0;
    for name in ["work.pptx", "charts.pptx"] {
        let deck = open(name);
        let receipt = &original[name];
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(dir.join(name)).unwrap())
            ),
            receipt["sha256"]
        );
        for slide in receipt["slides"].as_array().unwrap() {
            let page = slide["page"].as_u64().unwrap() as usize;
            let actual = deck.layouts[page]
                .as_ref()
                .unwrap()
                .objects
                .iter()
                .filter_map(|n| {
                    if let Object::Chart { rect, data, .. } = n {
                        Some((rect, data))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(actual.len(), slide["semantics"].as_array().unwrap().len());
            for (i, (rect, chart)) in actual.into_iter().enumerate() {
                chart_count += 1;
                let geom = &slide["charts"][i];
                for (a, b) in [
                    (rect.x, &geom["position"]["x"]),
                    (rect.y, &geom["position"]["y"]),
                    (rect.w, &geom["size"]["w"]),
                    (rect.h, &geom["size"]["h"]),
                ] {
                    assert!((f64::from(a) - b.as_f64().unwrap()).abs() < 0.05);
                }
                let office = &slide["semantics"][i];
                let kind = office["kind"].as_str().unwrap();
                if matches!(
                    kind,
                    "PIE" | "PIE_EXPLODED" | "DOUGHNUT" | "DOUGHNUT_EXPLODED"
                ) {
                    let Chart::Radial(data) = chart else {
                        panic!("{kind} not rendered")
                    };
                    assert_eq!(data.title, office["title"]);
                    assert_eq!(serde_json::json!(data.categories), office["categories"]);
                    assert_eq!(
                        data.series.len(),
                        office["series"].as_array().unwrap().len()
                    );
                    for (s, expected) in
                        data.series.iter().zip(office["series"].as_array().unwrap())
                    {
                        assert_eq!(s.name, expected["name"]);
                        assert_eq!(
                            s.points,
                            expected["values"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(Value::as_f64)
                                .collect::<Vec<_>>()
                        );
                    }
                    let slices = data.slices(rect.w, rect.h);
                    assert!(!slices.is_empty());
                    assert_eq!(kind.starts_with("DOUGHNUT"), slices[0].inner > 0.);
                    if let Some(samples) = slide["radialSamples"].as_array() {
                        let (mut matched, mut compared) = (0, 0);
                        for sample in samples {
                            for s in &slices {
                                let x = sample[0].as_f64().unwrap() as f32 - s.center.0;
                                let y = sample[1].as_f64().unwrap() as f32 - s.center.1;
                                let r = x.hypot(y);
                                let angle =
                                    (y.atan2(x) - s.start).rem_euclid(std::f32::consts::TAU);
                                if r > s.inner + 4.
                                    && r < s.outer - 4.
                                    && angle * r > 4.
                                    && (s.sweep - angle) * r > 4.
                                {
                                    compared += 1;
                                    matched += usize::from(
                                        sample[2].as_u64() == Some(s.color.into())
                                            && sample[3].as_u64().unwrap() > 230,
                                    );
                                }
                            }
                        }
                        println!("{kind} original interior colors: {matched}/{compared}");
                        assert!(compared > 100 && matched as f64 / compared as f64 > 0.90);
                    }
                    continue;
                }
                let Chart::Plot(data) = chart else {
                    panic!("{name} slide {page}: {chart:?}")
                };
                assert_eq!(
                    data.kind,
                    match kind {
                        "COLUMN_CLUSTERED" => Kind::Columns,
                        "AREA" => Kind::Area,
                        "BAR_STACKED" | "BAR_STACKED_100" => Kind::Bars,
                        "LINE_MARKERS" | "LINE_MARKERS_STACKED_100" => Kind::Line,
                        _ => panic!("{kind}"),
                    }
                );
                assert_eq!(data.title, office["title"]);
                assert_eq!(serde_json::json!(data.categories), office["categories"]);
                for (j, series) in data.series.iter().enumerate() {
                    let expected = &office["series"][j];
                    assert_eq!(series.name, expected["name"]);
                    assert_eq!(
                        series.points,
                        expected["values"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(Value::as_f64)
                            .collect::<Vec<_>>()
                    );
                    assert!(deck.pages[page].contains(&series.name));
                }
                let marks = data.marks(rect.w, rect.h);
                if data.kind == Kind::Area {
                    // The front series is fully visible. The rear series reaches
                    // both authored axis limits, so its original painted bounds
                    // calibrate the comparison independently of the two layouts.
                    let mut xmax = f32::NEG_INFINITY;
                    let mut xmin = f32::INFINITY;
                    let mut ymax = f32::NEG_INFINITY;
                    let mut ymin = f32::INFINITY;
                    let mut area = 0.;
                    for mark in &marks {
                        if let plot::Mark::Area(points, color) = mark {
                            for &(x, y) in points {
                                xmin = xmin.min(x);
                                xmax = xmax.max(x);
                                ymin = ymin.min(y);
                                ymax = ymax.max(y);
                            }
                            if *color == data.series[1].color {
                                area += ((points[1].0 - points[0].0)
                                    * (points[0].1 - points[3].1 + points[1].1 - points[2].1)
                                    * 0.5)
                                    .abs();
                            }
                        }
                    }
                    let native = area / ((xmax - xmin) * (ymax - ymin));
                    let raster = slide["raster"].as_array().unwrap();
                    let rear = raster[0]["components"].as_array().unwrap();
                    let extent = |axis: &str, dimension: &str| {
                        rear.iter()
                            .map(|r| r[axis].as_u64().unwrap() + r[dimension].as_u64().unwrap())
                            .max()
                            .unwrap()
                            - rear
                                .iter()
                                .map(|r| r[axis].as_u64().unwrap())
                                .min()
                                .unwrap()
                    };
                    let front: u64 = raster[1]["components"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|r| r["area"].as_u64().unwrap())
                        .sum();
                    let original = front as f32 / (extent("x", "w") * extent("y", "h")) as f32;
                    println!("Area fill fraction: original {original:.3}, native {native:.3}");
                    assert!(original > 0.1 && (original - native).abs() < 0.02);
                }
                if name == "charts.pptx" && page == 0 {
                    for series in &data.series {
                        let mut decoded: Vec<_> = marks
                            .iter()
                            .filter_map(|m| match m {
                                plot::Mark::Bar(b, c) if *c == series.color => Some(b),
                                _ => None,
                            })
                            .collect();
                        decoded.sort_by(|a, b| a.x.total_cmp(&b.x));
                        let painted = slide["raster"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|r| r["color"].as_u64() == Some(series.color.into()))
                            .unwrap();
                        let mut painted: Vec<_> = painted["components"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|p| p["area"].as_u64().unwrap() > 200)
                            .collect();
                        painted.sort_by_key(|r| r["x"].as_u64().unwrap());
                        assert_eq!(decoded.len(), 4);
                        assert_eq!(painted.len(), 4);
                        let oh = |k: usize| painted[k]["h"].as_f64().unwrap() as f32;
                        let ox = |k: usize| painted[k]["x"].as_f64().unwrap() as f32;
                        for k in 0..4 {
                            assert!((decoded[k].h / decoded[0].h - oh(k) / oh(0)).abs() < 0.05);
                            if k > 0 {
                                assert!(
                                    ((decoded[k].x - decoded[0].x) / (decoded[1].x - decoded[0].x)
                                        - (ox(k) - ox(0)) / (ox(1) - ox(0)))
                                    .abs()
                                        < 0.025
                                );
                            }
                            let fill_ratio = decoded[k].w / (decoded[1].x - decoded[0].x);
                            assert!(
                                (fill_ratio
                                    - painted[k]["w"].as_f64().unwrap() as f32 / (ox(1) - ox(0)))
                                .abs()
                                    < 0.015
                            );
                            compared_bars += 1;
                        }
                        assert!(decoded[0].y > decoded[1].y);
                        assert!(painted[0]["y"].as_u64() > painted[1]["y"].as_u64());
                    }
                }
                if kind == "BAR_STACKED_100" {
                    assert_eq!((data.min, data.max, data.major_unit), (0., 1., Some(0.1)));
                    assert_eq!(data.axis_format.as_ref().unwrap().display(0.5), "50%");
                    // The second category has 6 + 12 units; compare its two
                    // adjacent painted bars to the independently rendered pair.
                    let mut widths = Vec::new();
                    for series in &data.series {
                        let bars: Vec<_> = marks
                            .iter()
                            .filter_map(|m| match m {
                                plot::Mark::Bar(b, c) if *c == series.color && b.w > 1. => {
                                    Some(b.w)
                                }
                                _ => None,
                            })
                            .collect();
                        assert_eq!(bars.len(), 3);
                        widths.push(bars[0]);
                    }
                    let raster = slide["raster"].as_array().unwrap();
                    let blue = &raster[0]["components"][0];
                    let orange = raster[1]["components"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["y"] == blue["y"])
                        .unwrap();
                    let ratio = blue["w"].as_f64().unwrap() / orange["w"].as_f64().unwrap();
                    assert!((f64::from(widths[1] / widths[0]) - ratio).abs() < 0.03);
                }
                if data.kind == Kind::Line {
                    let mut baseline = vec![0.; data.categories.len()];
                    for series in &data.series {
                        let lines: Vec<_> = marks
                            .iter()
                            .filter_map(|m| match m {
                                plot::Mark::Line(s) if s.color == series.color => Some(s),
                                _ => None,
                            })
                            .collect();
                        assert_eq!(lines.len(), series.points.len() - 1);
                        let heights: Vec<_> = series
                            .points
                            .iter()
                            .enumerate()
                            .map(|(i, point)| {
                                if kind != "LINE_MARKERS_STACKED_100" {
                                    return point.unwrap();
                                }
                                let total: f64 = data
                                    .series
                                    .iter()
                                    .map(|s| s.points[i].unwrap().max(0.))
                                    .sum();
                                if total > 0. {
                                    baseline[i] += point.unwrap().max(0.) / total;
                                }
                                baseline[i]
                            })
                            .collect();
                        for (segment, points) in lines.iter().zip(heights.windows(2)) {
                            if (points[1] - points[0]).abs() < 1e-5 {
                                assert!((segment.b.1 - segment.a.1).abs() < 0.01);
                            } else {
                                assert_eq!(segment.b.1 > segment.a.1, points[1] < points[0]);
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        chart_count,
        original
            .as_object()
            .unwrap()
            .values()
            .map(|deck| deck["slides"]
                .as_array()
                .unwrap()
                .iter()
                .map(|slide| slide["semantics"].as_array().unwrap().len())
                .sum::<usize>())
            .sum::<usize>()
    );
    assert_eq!(compared_bars, 8);
    let external = open("external-chart.pptx");
    assert!(external.pages[0].contains("Chart has no readable internal cached part"));
    println!(
        "{chart_count} original chart frames checked. Eight drawn bar heights, spacing and widths compared to original ECharts canvas pixels. External reference stayed closed."
    );
}
#[test]
fn value_axis_respects_authored_decimal_and_percentage_labels() {
    for (code, value, expected) in [
        ("0%", 0.25, "25%"),
        ("0.00%", -0.125, "-12.50%"),
        ("0.000", 1.5, "1.500"),
        ("0", 3.25, "3"),
    ] {
        assert_eq!(
            super::AxisFormat::parse(code).unwrap().display(value),
            expected
        );
    }
    assert!(super::AxisFormat::parse("General").is_none());
    assert!(super::AxisFormat::parse("0.0%;[Red](0.0%)").is_none());
}

#[test]
fn radial_variants_report_the_reason_they_cannot_be_drawn() {
    let palette = Palette::default();
    let series = "<ser><idx val='0'/><order val='0'/><cat><strLit><ptCount val='1'/><pt idx='0'><v>A</v></pt></strLit></cat><val><numLit><ptCount val='1'/><pt idx='0'><v>1</v></pt></numLit></val></ser>";
    for (group, details, reason) in [
        (
            "ofPieChart",
            String::new(),
            "Split pie chart preview is unavailable",
        ),
        (
            "doughnutChart",
            format!("{}<holeSize val='90'/>", series.repeat(16)),
            "Doughnut rings are too narrow to preview",
        ),
    ] {
        let xml = format!(
            "<chartSpace xmlns='http://schemas.openxmlformats.org/drawingml/2006/chart'><chart><plotArea><{group}>{details}</{group}></plotArea></chart></chartSpace>"
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        assert!(
            matches!(Chart::read(doc.root_element(), &palette, 256),Chart::Unsupported(msg) if msg==reason)
        );
    }
}
