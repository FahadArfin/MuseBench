//! Bounded, dependency-free OBJ inspection for Studio. The caller owns file dialogs and storage.
//! This is deliberately a geometry-only preview: external files are never loaded.

use std::f32::consts::PI;

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_VERTICES: usize = 100_000;
const MAX_FACES: usize = 100_000;
const MAX_FACE_VERTICES: usize = 64;
const MAX_EDGES: usize = 300_000;

#[derive(Clone, Debug)]
pub(super) struct Mesh {
    vertices: Vec<[f32; 3]>,
    edges: Vec<(usize, usize)>,
    faces: usize,
    original: Vec<u8>,
    pub material_notice: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.35,
            zoom: 1.0,
        }
    }
}

impl Orbit {
    /// Input angles are radians. Clamp pitch and zoom to keep the view usable.
    pub fn rotate(&mut self, yaw: f32, pitch: f32) {
        if yaw.is_finite() && pitch.is_finite() {
            self.yaw = (self.yaw + yaw).rem_euclid(2.0 * PI);
            self.pitch = (self.pitch + pitch).clamp(-PI / 2.0, PI / 2.0);
        }
    }
    pub fn zoom_by(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.zoom = (self.zoom * factor).clamp(0.25, 4.0);
        }
    }
}

impl Mesh {
    /// Parses local UTF-8 OBJ geometry without resolving material libraries, textures or URLs.
    /// Unsupported directives are rejected so that a validated export has no hidden dependencies.
    pub fn import_obj(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err("OBJ must be between 1 byte and 8 MiB");
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "OBJ must be UTF-8")?;
        let mut vertices = Vec::new();
        let mut edges = Vec::new();
        let mut faces = 0usize;
        let mut material_notice = false;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let mut parts = line.split_whitespace();
            match parts.next() {
                None => {}
                Some("v") => {
                    let coords: Vec<_> = parts.collect();
                    if coords.len() != 3 || vertices.len() >= MAX_VERTICES {
                        return Err("Invalid or excessive OBJ vertices");
                    }
                    let mut v = [0.0f32; 3];
                    for (out, value) in v.iter_mut().zip(coords) {
                        *out = value.parse::<f32>().map_err(|_| "Invalid OBJ vertex")?;
                        if !out.is_finite() || out.abs() > 1.0e9 {
                            return Err("Invalid OBJ vertex");
                        }
                    }
                    vertices.push(v);
                }
                Some("f") => {
                    let tokens: Vec<_> = parts.collect();
                    if tokens.len() < 3
                        || tokens.len() > MAX_FACE_VERTICES
                        || faces >= MAX_FACES
                        || edges.len().saturating_add(tokens.len()) > MAX_EDGES
                    {
                        return Err("Invalid or excessive OBJ faces");
                    }
                    let mut face = Vec::with_capacity(tokens.len());
                    for token in tokens {
                        // Texture and normal references require independent index validation and
                        // are not supported by this geometry-only importer.
                        if token.contains('/') {
                            return Err("OBJ texture and normal indices are not supported");
                        }
                        let index = token.parse::<i64>().map_err(|_| "Invalid OBJ face index")?;
                        let resolved = if index > 0 {
                            index - 1
                        } else if index < 0 {
                            vertices.len() as i64 + index
                        } else {
                            return Err("OBJ indices cannot be zero");
                        };
                        if resolved < 0 || resolved as usize >= vertices.len() {
                            return Err("OBJ face index is out of range");
                        }
                        face.push(resolved as usize);
                    }
                    for i in 0..face.len() {
                        edges.push((face[i], face[(i + 1) % face.len()]));
                    }
                    faces += 1;
                }
                Some("o" | "g" | "s") => {}
                Some("usemtl") => {
                    material_notice = true;
                }
                // No external references, even if the user chooses a trusted local OBJ.
                Some("mtllib") => {
                    return Err("OBJ material libraries are not supported; export geometry only")
                }
                Some(_) => return Err("Unsupported OBJ directive; export geometry only"),
            }
        }
        if vertices.is_empty() || faces == 0 {
            return Err("OBJ needs vertices and faces");
        }
        let mut min = vertices[0];
        let mut max = vertices[0];
        for v in &vertices {
            for axis in 0..3 {
                min[axis] = min[axis].min(v[axis]);
                max[axis] = max[axis].max(v[axis]);
            }
        }
        let extent = (0..3).map(|i| max[i] - min[i]).fold(0.0f32, f32::max);
        if extent <= f32::EPSILON {
            return Err("OBJ has no visible extent");
        }
        for v in &mut vertices {
            for i in 0..3 {
                v[i] = (v[i] - (min[i] + max[i]) * 0.5) / extent;
            }
        }
        Ok(Self {
            vertices,
            edges,
            faces,
            original: bytes.to_vec(),
            material_notice,
        })
    }
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }
    pub fn face_count(&self) -> usize {
        self.faces
    }
    /// Normalized orthographic line segments, suitable for a clipped local canvas.
    pub fn projected_edges(&self, orbit: Orbit) -> Vec<([f32; 2], [f32; 2])> {
        let yaw = if orbit.yaw.is_finite() {
            orbit.yaw
        } else {
            0.0
        };
        let pitch = if orbit.pitch.is_finite() {
            orbit.pitch.clamp(-PI / 2.0, PI / 2.0)
        } else {
            0.0
        };
        let zoom = if orbit.zoom.is_finite() {
            orbit.zoom.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let points: Vec<_> = self
            .vertices
            .iter()
            .map(|v| {
                let x = cy * v[0] + sy * v[2];
                let z = -sy * v[0] + cy * v[2];
                [x * zoom, (cp * v[1] - sp * z) * zoom]
            })
            .collect();
        self.edges
            .iter()
            .map(|&(a, b)| (points[a], points[b]))
            .collect()
    }
    /// Original geometry-only OBJ, available only after successful validation.
    pub fn export_obj(&self) -> &[u8] {
        &self.original
    }
}

/// Entitlement is unknown until a trusted Code capability check supplies a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CodeEligibility {
    Unknown,
    Eligible,
    Ineligible,
}
impl CodeEligibility {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Code subscription and Nano or Pro eligibility not verified",
            Self::Eligible => {
                "Code eligibility reported; generation requires a supported Code integration"
            }
            Self::Ineligible => "Code subscription or Nano or Pro eligibility unavailable",
        }
    }
}

pub(super) const EXPORT_GUIDANCE: &str = "Geometry-only OBJ: in Blender use File > Import > Wavefront (.obj). For Unreal Engine, export FBX from Blender and import it as a static mesh; verify scale, orientation and materials. Textures and materials are not included in this preview.";

#[cfg(test)]
mod tests {
    use super::*;
    const TRIANGLE: &[u8] = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    #[::core::prelude::v1::test]
    fn imports_projects_and_preserves_valid_geometry() {
        let mesh = Mesh::import_obj(TRIANGLE).unwrap();
        assert_eq!((mesh.vertex_count(), mesh.face_count()), (3, 1));
        assert_eq!(mesh.export_obj(), TRIANGLE);
        assert_eq!(mesh.projected_edges(Orbit::default()).len(), 3);
        let mut view = Orbit::default();
        view.rotate(1.0, 0.2);
        assert_ne!(
            mesh.projected_edges(view),
            mesh.projected_edges(Orbit::default())
        );
    }
    #[::core::prelude::v1::test]
    fn rejects_untrusted_references_and_bad_geometry() {
        for input in [
            "v NaN 0 0\nf 1 1 1",
            "v 0 0 0\nf 0 1 1",
            "v 0 0 0\nf 1 2 3",
            "mtllib ../../x.mtl",
            "v 0 0 0\nf 1/1 1/1 1/1",
        ] {
            assert!(Mesh::import_obj(input.as_bytes()).is_err(), "{input}");
        }
        assert!(Mesh::import_obj(&vec![b'x'; MAX_BYTES + 1]).is_err());
    }
    #[::core::prelude::v1::test]
    fn negative_indices_and_view_bounds() {
        let mesh = Mesh::import_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf -3 -2 -1\n").unwrap();
        let mut orbit = Orbit::default();
        orbit.rotate(f32::NAN, 0.0);
        orbit.zoom_by(f32::INFINITY);
        orbit.zoom_by(100.0);
        assert_eq!(orbit.zoom, 4.0);
        assert!(mesh
            .projected_edges(orbit)
            .iter()
            .all(|(a, b)| a.iter().chain(b.iter()).all(|v| v.is_finite())));
    }
}

/// Local, ephemeral viewer state. Imported bytes remain in memory until replaced.
#[derive(Default)]
pub(super) struct MeshViewer {
    example: Option<usize>,
    mesh: Option<Mesh>,
    orbit: Orbit,
    message: String,
}

pub(super) const EXAMPLES: [(&str, &str); 9] = [
    ("Camera","Retro camera"), ("Knot","Twisted sculpture"), ("Mug","Ceramic mug"),
    ("Console","Handheld console"), ("Helix","Helical stack"), ("Lamp","Mushroom lamp"),
    ("Chair","Lounge chair"), ("Coil","Toroidal coil"), ("Vase","Ceramic vase"),
];
const MODELS: [&[u8]; 9] = [
    include_bytes!("studio/model0.obj"),
    include_bytes!("studio/model1.obj"),
    include_bytes!("studio/model2.obj"),
    include_bytes!("studio/model3.obj"),
    include_bytes!("studio/model4.obj"),
    include_bytes!("studio/model5.obj"),
    include_bytes!("studio/model6.obj"),
    include_bytes!("studio/model7.obj"),
    include_bytes!("studio/model8.obj"),
];
pub(super) fn thumbnail(i: usize) -> impl super::IntoElement {
    use super::*;
    static IMAGES: std::sync::OnceLock<Vec<Arc<Image>>> = std::sync::OnceLock::new();
    let images = IMAGES.get_or_init(|| {
        let bytes: [&[u8];9] = [
            include_bytes!("studio/model0.png"),
            include_bytes!("studio/model1.png"),
            include_bytes!("studio/model2.png"),
            include_bytes!("studio/model3.png"),
            include_bytes!("studio/model4.png"),
            include_bytes!("studio/model5.png"),
            include_bytes!("studio/model6.png"),
            include_bytes!("studio/model7.png"),
            include_bytes!("studio/model8.png"),
        ];
        bytes.iter().map(|data| Arc::new(Image::from_bytes(ImageFormat::Png,data.to_vec()))).collect()
    });
    img(images[i].clone()).size_full().object_fit(ObjectFit::Cover)
}
impl MeshViewer {
    pub(super) fn example(&self) -> Option<usize> { self.example }
    pub(super) fn open_example(&mut self,i:usize) {
        match Mesh::import_obj(MODELS[i]) {
            Ok(mesh) => { self.example=Some(i); self.mesh=Some(mesh); self.orbit=Orbit::default(); self.message.clear(); }
            Err(e) => self.message=e.into(),
        }
    }
}
#[cfg(test)]
#[test]
fn studio_models_are_valid() {
    for bytes in MODELS {
        let mesh = Mesh::import_obj(bytes).unwrap();
        assert!(mesh.face_count()>0 && mesh.vertex_count()>0);
        assert_eq!(mesh.export_obj(),bytes);
    }
}

/// Render a keyboard-accessible, button-controlled orthographic orbit preview.
pub(super) fn view(
    state: &MeshViewer,
    cx: &mut super::Context<super::OrdinaryStartupView>,
) -> super::Div {
    use super::*;
    use gpui_kit::{canvas, point, PathBuilder};

    let title = state.example.map(|i| EXAMPLES[i].0).unwrap_or("OBJ");
    let mut panel = div().flex().flex_col().gap_2().w_full().rounded(px(18.))
        .bg(cx.theme().muted).p_3().mb_2()
        .child(div().flex().items_center().justify_between()
        .child(div().flex().gap_2().items_center()
            .child(gpui_kit::component::Icon::new(ShellIcon::Boxes).size(px(17.)))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Wireframe")))
        .child(Button::new("studio.mesh.import").ghost().label("Paste OBJ").on_activate(false, cx.listener(|v, _, _, cx| {
            let state = &mut v.studio.mesh;
            match cx.read_from_clipboard().and_then(|item| item.text()) {
                Some(text) => match Mesh::import_obj(text.as_bytes()) {
                    Ok(mesh) => { state.example = None; state.mesh = Some(mesh); state.orbit = Orbit::default(); state.message = "".into(); }
                    Err(error) => { state.message = format!("Import failed: {error}. The previous mesh is unchanged."); }
                },
                None => { state.message = "Clipboard has no OBJ text.".into(); }
            }
            cx.notify();
        }))));
    if !state.message.is_empty() {
        panel = panel.child(state.message.clone());
    }
    if let Some(mesh) = &state.mesh {
        // A bounded sample keeps large imported meshes responsive during repaint.
        let all = mesh.projected_edges(state.orbit);
        let stride = all.len().div_ceil(20_000).max(1);
        let edges: Vec<_> = all.into_iter().step_by(stride).collect();
        let preview = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let scale = f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.75;
                let center_x = bounds.origin.x + bounds.size.width * 0.5;
                let center_y = bounds.origin.y + bounds.size.height * 0.5;
                let mut path = PathBuilder::stroke(px(1.));
                for (a, b) in &edges {
                    path.move_to(point(
                        center_x + px(a[0] * scale),
                        center_y - px(a[1] * scale),
                    ));
                    path.line_to(point(
                        center_x + px(b[0] * scale),
                        center_y - px(b[1] * scale),
                    ));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(0x9ecbff));
                }
            },
        )
        .absolute()
        .size_full();
        panel = panel
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(260.))
                    .overflow_hidden()
                    .rounded_lg()
                    .bg(rgb(0x20242d))
                    .child(preview),
            );
        let mut controls = div().flex().flex_wrap().gap_1();
        for (i, (label, yaw, pitch, zoom)) in [
            ("Rotate left", -0.25, 0.0, 1.0),
            ("Rotate right", 0.25, 0.0, 1.0),
            ("Rotate up", 0.0, -0.25, 1.0),
            ("Rotate down", 0.0, 0.25, 1.0),
            ("Zoom in", 0.0, 0.0, 1.25),
            ("Zoom out", 0.0, 0.0, 0.8),
        ]
        .into_iter()
        .enumerate()
        {
            controls = controls.child(
                Button::new(("studio.mesh.orbit", i))
                    .ghost().compact().tooltip(label).accessibility_label(label)
                    .label(["←","→","↑","↓","+","−"][i])
                    .on_activate(
                        false,
                        cx.listener(move |v, _, _, cx| {
                            v.studio.mesh.orbit.rotate(yaw, pitch);
                            v.studio.mesh.orbit.zoom_by(zoom);
                            cx.notify();
                        }),
                    ),
            );
        }
        controls = controls.child(Button::new("studio.mesh.reset").compact().ghost().rounded_full()
            .icon(ShellIcon::RefreshCw).tooltip("Reset view").accessibility_label("Reset view")
            .on_activate(false,cx.listener(|v,_,_,cx| {
                v.studio.mesh.orbit = Orbit::default();
                cx.notify();
            })));
        panel = panel
            .child(controls.child(div().flex_1()).child(
                Button::new("studio.mesh.export").compact().ghost().tooltip("Copy mesh geometry without materials")
                    .label("Copy OBJ")
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            if let Some(mesh) = &v.studio.mesh.mesh {
                                // The source passed UTF-8 validation during import.
                                if let Ok(text) = std::str::from_utf8(mesh.export_obj()) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        text.to_owned(),
                                    ));
                                    v.studio.mesh.message =
                                        "Copied".into();
                                }
                            }
                            cx.notify();
                        }),
                    ),
            ));
        if mesh.material_notice {
            panel = panel
                .child("Geometry only. Materials excluded.");
        }
    }
    panel
}
