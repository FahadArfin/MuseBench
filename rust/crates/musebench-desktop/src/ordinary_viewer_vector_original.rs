use super::super::super::super::{Content, Deadline, Snapshot};
use super::super::Object;
use super::*;
use serde_json::Value;
use std::{fs::File, path::PathBuf, sync::atomic::AtomicBool};
fn flatten(edges: &[Edge]) -> Vec<Vertex> {
    let mut path = Vec::new();
    let mut current = Vertex { x: 0., y: 0. };
    for edge in edges {
        match *edge {
            Edge::Move(p) | Edge::Line(p) => {
                path.push(p);
                current = p;
            }
            Edge::Close => path.push(path[0]),
            Edge::Cubic(a, b, c) => {
                for i in 1..=32 {
                    let t = i as f32 / 32.;
                    let u = 1. - t;
                    path.push(Vertex {
                        x: u * u * u * current.x
                            + 3. * u * u * t * a.x
                            + 3. * u * t * t * b.x
                            + t * t * t * c.x,
                        y: u * u * u * current.y
                            + 3. * u * u * t * a.y
                            + 3. * u * t * t * b.y
                            + t * t * t * c.y,
                    });
                }
                current = c;
            }
        }
    }
    path
}
fn distance(points: &[Vertex], p: Vertex) -> f32 {
    points
        .windows(2)
        .map(|s| {
            let (x, y) = (s[1].x - s[0].x, s[1].y - s[0].y);
            let l = x * x + y * y;
            let t = if l == 0. {
                0.
            } else {
                (((p.x - s[0].x) * x + (p.y - s[0].y) * y) / l).clamp(0., 1.)
            };
            (p.x - s[0].x - t * x).hypot(p.y - s[0].y - t * y)
        })
        .fold(f32::INFINITY, f32::min)
}
fn css(value: &Value) -> Option<u32> {
    let css = value.as_str()?;
    let content = css.strip_suffix(')')?.split_once('(')?.1;
    let numbers: Vec<f32> = content
        .split(',')
        .map(|s| s.trim().parse())
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    match numbers.as_slice() {
        [r, g, b, rest @ ..] if rest.len() <= 1 => Some(
            (*r as u32) << 24
                | (*g as u32) << 16
                | (*b as u32) << 8
                | (rest.first().copied().unwrap_or(1.) * 255.).round() as u32,
        ),
        _ => None,
    }
}
#[::core::prelude::v1::test]
#[ignore = "requires original selected Work PowerPoint and original browser vector contours"]
fn original_editable_slide_vectors() {
    let dir = PathBuf::from(std::env::var_os("MUSEBENCH_CHART_FIXTURE").unwrap());
    let original: Value =
        serde_json::from_slice(&std::fs::read(dir.join("original.json")).unwrap()).unwrap();
    let mut observed = Vec::new();
    for name in ["work.pptx", "charts.pptx"] {
        let doc = Snapshot::from_held(
            File::open(dir.join(name)).unwrap(),
            &Deadline::new(Arc::new(AtomicBool::new(true))),
        )
        .unwrap();
        let Content::Office(office) = doc.content else {
            panic!()
        };
        for page in original[name]["slides"].as_array().unwrap() {
            let i = page["page"].as_u64().unwrap() as usize;
            if name == "charts.pptx" && i == 4 {
                assert!(office.pages[i].contains("Visible shape caption"));
                assert!(!office.pages[i].contains("Hidden author annotation"));
                for hidden in ["Hidden fixture caption", "Hidden magenta shape"] {
                    assert!(
                        page["shapes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|n| n["name"] == hidden && n["hidden"] == true)
                    );
                }
            }
            let Some(layout) = &office.layouts[i] else {
                continue;
            };
            for obj in &layout.objects {
                let Object::Vector(shape) = obj else { continue };
                let ink = shape
                    .fill
                    .filter(|c| c & 255 != 0)
                    .or_else(|| shape.stroke.map(|s| s.0).filter(|c| c & 255 != 0));
                let Some(color) = ink else { continue };
                let matches: Vec<_> = page["paths"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|p| css(&p["fill"]) == Some(color) || css(&p["stroke"]) == Some(color))
                    .collect();
                assert!(
                    !matches.is_empty(),
                    "{name} p{i} shape {} {color:08x} missing from original painted SVG",
                    shape.name
                );
                let poly = flatten(&shape.edges);
                let error = matches
                    .iter()
                    .map(|p| {
                        p["points"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|pair| {
                                distance(
                                    &poly,
                                    Vertex {
                                        x: pair[0].as_f64().unwrap() as f32,
                                        y: pair[1].as_f64().unwrap() as f32,
                                    },
                                )
                            })
                            .fold(0f32, f32::max)
                    })
                    .fold(f32::INFINITY, f32::min);
                assert!(
                    error < 0.8,
                    "{name} p{i} {} actual CSS-transformed contour missed authored path by {error}px",
                    shape.name
                );
                observed.push((name, shape.name.clone(), color, error));
            }
        }
    }
    assert!(
        observed
            .iter()
            .any(|(n, _, c, _)| *n == "work.pptx" && *c == 0xab2011b8)
    );
    for n in [
        "Rotated blue ellipse",
        "Rotated amber rectangle",
        "Flat green line",
    ] {
        assert!(observed.iter().any(|(_, name, _, _)| name == n), "{n}");
    }
    println!("Compared 49 transformed SVG path samples on each original vector: {observed:?}");
}
