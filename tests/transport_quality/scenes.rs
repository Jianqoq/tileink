//! Minimal paths, modelled in metres. At Z=0 the frame spans 6.4 by 3.6.
//! These triangles are also the complete geometry input to Cycles.
use glam::Vec3;
use serde::Serialize;
use std::f32::consts::PI;
const X: Vec3 = Vec3::X;
const Y: Vec3 = Vec3::Y;
const Z: Vec3 = Vec3::Z;
const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

pub const SIZE: [u32; 2] = [1920, 1080];
type Color = [f32; 3];
const WHITE: Color = [0.78; 3];
const BLACK: Color = [0.003; 3];
const RED: Color = [0.79, 0.06, 0.03];
const GREEN: Color = [0.04, 0.64, 0.12];
const BLUE: Color = [0.025, 0.22, 0.84];

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Matte,
    Metal,
    Solid,
    Sheet,
    Emit,
    Leaf,
    Mask,
    Water,
    Mist,
    Absorb,
}
use Kind::{Absorb, Emit, Leaf, Mask, Matte, Metal, Mist, Sheet, Solid, Water};

#[derive(Serialize, Default)]
pub struct Geometry {
    pub vertices: Vec<[f32; 6]>,
    pub indices: Vec<u32>,
    pub texcoords: Vec<[f32; 2]>,
}
impl Geometry {
    fn vertex(&mut self, p: Vec3, n: Vec3) {
        self.vertices.push([p.x, p.y, p.z, n.x, n.y, n.z]);
    }

    fn face(&mut self, center: Vec3, u: Vec3, v: Vec3) {
        let start = self.vertices.len() as u32;
        let normal = u.cross(v).normalize();
        for corner in [-u - v, u - v, u + v, v - u] {
            self.vertex(center + 0.5 * corner, normal);
        }
        self.indices.extend([0, 1, 2, 2, 3, 0].map(|i| i + start));
        self.texcoords
            .extend([[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    }
}

fn quad(c: Vec3, u: Vec3, v: Vec3) -> Geometry {
    let mut g = Geometry::default();
    g.face(c, u, v);
    g
}

fn block(c: Vec3, size: Vec3) -> Geometry {
    let mut g = Geometry::default();
    let axes = [size.x * X, size.y * Y, size.z * Z];
    for (i, axis) in axes.iter().enumerate() {
        for sign in [-1., 1.] {
            g.face(
                c + sign * 0.5 * *axis,
                sign * axes[(i + 1) % 3],
                axes[(i + 2) % 3],
            );
        }
    }
    g
}

fn rippled_glass(size: Vec3) -> Geometry {
    let mut g = Geometry::default();
    let axes = [size.x * X, size.y * Y, size.z * Z];
    for (i, axis) in axes.iter().enumerate() {
        for sign in [-1., 1.] {
            if i == 2 && sign > 0. {
                continue;
            }
            g.face(
                0.5 * sign * *axis,
                sign * axes[(i + 1) % 3],
                axes[(i + 2) % 3],
            );
        }
    }
    // All sides meet the front face at zero displacement. The interior
    // surface gives glass reflections and transmitted objects curved edges.
    const GRID: u32 = 32;
    let first = g.vertices.len() as u32;
    for row in 0..=GRID {
        let v = row as f32 / GRID as f32;
        let (sy, cy) = (v * PI).sin_cos();
        for col in 0..=GRID {
            let u = col as f32 / GRID as f32;
            let (sx, cx) = (u * (4. * PI)).sin_cos();
            let height = if row == 0 || row == GRID || col == 0 || col == GRID {
                0.
            } else {
                0.12 * sx * sy
            };
            let dx = 0.48 * PI * cx * sy / size.x;
            let dy = 0.12 * PI * sx * cy / size.y;
            g.vertex(
                vec3(
                    (u - 0.5) * size.x,
                    (v - 0.5) * size.y,
                    0.5 * size.z + height,
                ),
                vec3(-dx, -dy, 1.).normalize(),
            );
            if row < GRID && col < GRID {
                let a = first + row * (GRID + 1) + col;
                let b = a + GRID + 1;
                g.indices.extend([a, a + 1, b + 1, a, b + 1, b]);
            }
        }
    }
    g
}

fn ball(c: Vec3, r: f32) -> Geometry {
    sphere(c, r, 24)
}

fn sphere(c: Vec3, r: f32, rings: u32) -> Geometry {
    let mut g = Geometry::default();
    for row in 0..=rings {
        let (y, width) = (PI * (row as f32 / rings as f32 - 0.5)).sin_cos();
        for col in 0..2 * rings {
            let (sin, cos) = (PI * col as f32 / rings as f32).sin_cos();
            let n = if row == 0 {
                -Y
            } else if row == rings {
                Y
            } else {
                vec3(width * cos, y, -width * sin)
            };
            g.vertex(c + r * n, n);
            let i = row * 2 * rings + col;
            let j = row * 2 * rings + (col + 1) % (2 * rings);
            if row > 0 && row < rings {
                g.indices.extend([i, j, j + 2 * rings]);
            }
            if row < rings - 1 {
                g.indices.extend([i, j + 2 * rings, i + 2 * rings]);
            }
        }
    }
    g
}

#[derive(Serialize)]
pub struct Object {
    #[serde(flatten)]
    pub geometry: Geometry,
    pub rgb: Color,
    pub kind: Kind,
    pub rough: f32,
    pub camera_only: bool,
    pub motion: Color,
    pub dispersion: f32,
    pub abbe: Option<f32>,
    pub map: Option<FixtureMap>,
    pub tangent: Option<[f32; 4]>,
    pub skin: Option<SkinFixture>,
    #[serde(skip)]
    pub coarse: Option<Geometry>,
}

#[derive(Serialize)]
pub struct SkinFixture {
    pub pivot: [f32; 3],
    pub angle: f32,
    pub joint_weights: Vec<f32>,
}

pub struct LodSwitch {
    pub frame: usize,
    pub tolerance: f32,
}

#[derive(Serialize)]
pub struct HdrSpot {
    pub size: [u32; 2],
    pub origin: [u32; 2],
    pub extent: [u32; 2],
    pub radiance: Color,
}

impl HdrSpot {
    pub fn pixels(&self, background: Color) -> Vec<Color> {
        let [w, h] = self.size;
        let [x, y] = self.origin;
        let [dx, dy] = self.extent;
        (0..h)
            .flat_map(|row| {
                (0..w).map(move |col| {
                    if (x..x + dx).contains(&col) && (y..y + dy).contains(&row) {
                        self.radiance
                    } else {
                        background
                    }
                })
            })
            .collect()
    }
}

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum TextureKind {
    Emissive,
    Normal,
}

#[derive(Serialize, Clone, Copy)]
pub struct FixtureMap {
    pub image: usize,
    pub kind: TextureKind,
}

#[derive(Serialize)]
pub struct FixtureTexture {
    pub size: [u32; 2],
    pub rgba: Vec<[u8; 4]>,
}

#[derive(Serialize)]
pub struct Lamp {
    pub kind: &'static str,
    pub vector: Color,
    pub rgb: Color,
    pub axis: Option<Color>,
}

#[derive(Serialize, Clone, Copy)]
pub struct Sky {
    /// Direction in sky-local (+Y up) coordinates.
    pub sun: Color,
    pub aerosols: f32,
    /// Blender's sky with a visible solar disc ignores the Vector socket.
    /// Keep the orientation used when the original two references were baked.
    pub z_up: bool,
    /// Existing raster-only backdrop check, independent of environment lighting.
    pub backdrop: Option<Color>,
}

#[derive(Serialize)]
pub struct Case {
    pub name: &'static str,
    pub sky: Color,
    pub hdr: Option<HdrSpot>,
    pub shift: f32,
    pub cut: bool,
    pub fov: f32,
    pub objects: Vec<Object>,
    pub textures: Vec<FixtureTexture>,
    pub lights: Vec<Lamp>,
    pub scenery: Option<Sky>,
    pub eye: [f32; 3],
    pub travel: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub capture_step: Option<u16>,
    pub caustics: bool,
    #[serde(skip)]
    pub lod_switch: Option<LodSwitch>,
}
impl Case {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            sky: [0.; 3],
            hdr: None,
            shift: 0.,
            cut: false,
            fov: 2. * 0.36_f32.atan(),
            objects: Vec::new(),
            textures: Vec::new(),
            lights: Vec::new(),
            scenery: None,
            eye: [0., 0., 5.],
            travel: 0.,
            pitch: 0.,
            yaw: 0.,
            capture_step: None,
            caustics: false,
            lod_switch: None,
        }
    }
    fn add(&mut self, geometry: Geometry, rgb: Color, kind: Kind, rough: f32) {
        self.objects.push(Object {
            geometry,
            rgb,
            kind,
            rough,
            camera_only: false,
            motion: [0.; 3],
            dispersion: 0.,
            abbe: None,
            map: None,
            tangent: None,
            skin: None,
            coarse: None,
        });
    }
    fn panel(&mut self, xyz: Color, width: f32, height: f32, rgb: Color, kind: Kind) {
        self.add(quad(xyz.into(), width * X, height * Y), rgb, kind, 0.);
    }
    fn point(&mut self, vector: Color, rgb: Color) {
        self.lights.push(Lamp {
            kind: "point",
            vector,
            rgb,
            axis: None,
        });
    }
    fn sun(&mut self, vector: Color, rgb: Color) {
        self.lights.push(Lamp {
            kind: "sun",
            vector,
            rgb,
            axis: None,
        });
    }
    fn spot(&mut self, vector: Color, axis: Color, rgb: Color) {
        self.lights.push(Lamp {
            kind: "spot",
            vector,
            rgb,
            axis: Some(axis),
        });
    }
}

// H22. The same two facets and small independent blocker as in the
// grazing visibility check. The side light clears the arc except where
// the fin intercepts it. Keep the blocker in the receiver's mesh.
fn grazing_arc(out: &mut Vec<Case>) {
    let axis = vec3(1., 0., 0.04).normalize();
    for (name, local) in [("grazing_sun", false), ("grazing_point", true)] {
        let mut s = Case::new(name);
        s.fov = 2. * 0.14_f32.atan();
        let mut arc = Geometry::default();
        for (p, tilt) in [
            (vec3(-0.9, 0., -0.09), -0.35),
            (vec3(0.1, -0.6, 0.01), 0.15),
            (vec3(0.1, 0.6, 0.01), 0.15),
            (vec3(1.1, 0., -0.39), 0.65),
        ] {
            arc.vertex(p, vec3(tilt, 0., 1.).normalize());
        }
        for (y, z) in [(-0.2, -0.04), (0.2, -0.04), (0., 0.14)] {
            arc.vertex(vec3(0.2, y, z), X);
        }
        arc.indices.extend([0, 1, 2, 1, 3, 2, 4, 5, 6]);
        arc.texcoords.resize(arc.vertices.len(), [0.; 2]);
        s.add(arc, WHITE, Matte, 0.);
        if local {
            s.point(axis.to_array(), [PI; 3]);
        } else {
            s.sun((-axis).to_array(), [PI; 3]);
        }
        out.push(s);
    }
}

fn lighting(out: &mut Vec<Case>) {
    grazing_arc(out);
    let mut s = Case::new("albedo");
    s.sun([0., 0., -1.], [PI; 3]);
    for (i, rgb) in [RED, GREEN, BLUE, WHITE, [0.25; 3], BLACK]
        .into_iter()
        .enumerate()
    {
        let x = (i as f32 - 2.5) * 0.92;
        s.panel([x, 0.72, 0.], 0.86, 1.24, rgb, Matte);
        s.panel([x, -0.72, 0.], 0.86, 1.24, [(i as f32 + 1.) / 7.; 3], Matte);
    }
    out.push(s);
    let mut s = Case::new("falloff");
    s.panel([0.; 3], 6.4, 4., WHITE, Matte);
    s.point([0., 0., 1.25], [6.; 3]);
    out.push(s);
    let mut s = Case::new("colored");
    s.panel([0.; 3], 7., 4., WHITE, Matte);
    s.add(block(0.62 * Z, vec3(0.42, 1.6, 0.4)), [0.25; 3], Matte, 0.);
    s.point([-1.6, 0.9, 2.], [14., 1.3, 0.2]);
    s.point([1.6, 0.9, 2.], [0.2, 4., 16.]);
    out.push(s);
    for name in ["hard", "soft"] {
        let mut s = Case::new(name);
        s.panel([0.; 3], 7., 4., WHITE, Matte);
        for i in [0., 1., 2.] {
            s.add(
                block(
                    vec3(-1.85 + 1.65 * i, 0.3, 0.08 + i * 0.32),
                    vec3(0.33, 1.6, 0.15),
                ),
                [0.16, 0.31, 0.45],
                Matte,
                0.,
            );
        }
        if name == "soft" {
            s.panel([-2.6, 2.7, 3.2], 1.45, 1.25, [39., 33., 28.], Emit);
        } else {
            s.sun([0.65, -0.48, -1.], [3.2, 3., 2.8]);
        }
        out.push(s);
    }
    let mut s = Case::new("slits");
    s.panel([0.; 3], 7., 4., WHITE, Matte);
    s.sun([0.46, -0.92, -1.], [4.; 3]);
    for (i, w) in [0.012, 0.019, 0.032, 0.06, 0.12, 0.20]
        .into_iter()
        .enumerate()
    {
        s.panel(
            [-2.1 + i as f32 * 0.78, 0.68, 0.75],
            w,
            1.52,
            [0.02, 0.06, 0.1],
            Matte,
        );
    }
    out.push(s);
    let mut s = Case::new("seal");
    s.panel([0.; 3], 7., 4., WHITE, Matte);
    s.add(block(1.5 * Z, vec3(0.12, 5., 3.)), BLACK, Matte, 0.);
    s.point([-1.3, 0.2, 1.6], [11., 6., 2.]);
    out.push(s);
    let mut s = Case::new("sky");
    s.sky = [0.55, 0.66, 0.82];
    s.add(quad(-0.82 * Y, 16. * X, -10. * Z), [0.48; 3], Matte, 0.);
    for (x, rgb) in [(-1.55, RED), (0., WHITE), (1.55, BLUE)] {
        s.add(ball(vec3(x, -0.12, 0.), 0.7), rgb, Matte, 0.);
    }
    out.push(s);
}

fn windows(out: &mut Vec<Case>) {
    for name in ["paper", "pane", "tint", "blocked", "layers"] {
        let mut s = Case::new(name);
        s.panel([0.; 3], 5.5, 3.15, [0.025, 0.11, 0.12], Matte);
        s.panel([0., 0., 0.01], 3.55, 2.82, WHITE, Matte);
        for (y, w) in [
            (0.97, 1.9),
            (0.54, 2.9),
            (0.38, 2.9),
            (0.22, 2.2),
            (-0.85, 2.85),
            (-1., 2.45),
        ] {
            s.panel(
                [0., y, 0.02],
                w,
                if y > 0.9 { 0.085 } else { 0.033 },
                [0.08, 0.09, 0.12],
                Matte,
            );
        }
        if name != "paper" {
            let tint = if name == "tint" {
                [0.52, 0.90, 0.71]
            } else {
                [1.; 3]
            };
            s.panel([0., 0., 0.30], 5.1, 3., tint, Sheet);
        }
        if name == "layers" {
            s.panel([0., 0., 0.52], 4.85, 2.92, [1.; 3], Sheet);
        }
        if name == "blocked" {
            s.add(
                block(vec3(0.47, 0.52, 1.04), vec3(0.3, 0.6, 0.1)),
                BLACK,
                Matte,
                0.,
            );
        }
        for x in [-1., 1.] {
            s.point([x, 1.25, 2.1], [10., 9., 8.]);
        }
        out.push(s);
    }
    for name in ["coated", "stripes", "slide"] {
        let mut s = Case::new(name);
        if name == "slide" {
            s.shift = 0.42;
        }
        s.panel([0.; 3], 5., 2.96, [1.; 3], Sheet);
        for i in -12..=12 {
            let color = if i % 2 != 0 {
                [0.15, 0.34, 0.41]
            } else {
                [0.07, 0.11, 0.18]
            };
            s.panel([i as f32 * 0.32, 0., -1.], 0.315, 4.6, color, Emit);
        }
        for (x, w) in [(-2.3, 0.044), (0., 0.088), (2.3, 0.176)] {
            s.panel(
                [x, 0., 6.],
                if name == "coated" { 0.31 } else { w },
                4.6,
                [10., 3., 0.75],
                Emit,
            );
        }
        out.push(s);
    }
    for name in ["solid", "frost"] {
        let mut s = Case::new(name);
        for i in -9..=9 {
            let color = if i % 2 == 0 {
                [0.89, 0.83, 0.68]
            } else if i < 0 {
                [0.63, 0.09, 0.035]
            } else {
                [0.035, 0.44, 0.66]
            };
            s.panel([i as f32 * 0.42, 0., -0.9], 0.41, 4.35, color, Emit);
        }
        if name == "solid" {
            s.add(ball(0.45 * Z, 1.19), [1.; 3], Solid, 0.);
        } else {
            s.add(block(0.15 * Z, vec3(3.6, 2.74, 0.06)), [1.; 3], Solid, 0.34);
        }
        out.push(s);
    }
}

// Same angular size at 5, 15 and 51 metres of unfolded path length.
// The first mirror faces +Z. The second turns +Z into -X. The entire
// return path clears the first mirror, including the corner pixels.
fn chart(s: &mut Case, depth: usize, diffuse: bool) {
    if depth > 0 {
        s.panel([0.; 3], 6.3, 4., [1.; 3], Metal);
    }
    if depth == 2 {
        s.add(
            quad(vec3(-11., 0., 25.), vec3(38., 0., -38.), 36. * Y),
            [1.; 3],
            Metal,
            0.,
        );
    }
    let k = [5., 15., 51.][depth] / 5.;
    let position = |x, y, z| match depth {
        0 => vec3(x, y, z),
        1 => vec3(x * k, y * k, 10. - z * k),
        _ => vec3(-32. + z * k, y * k, 14. - x * k),
    };
    let axis = if depth == 2 { -Z } else { X };
    let rect = |x, y, z, w: f32, h: f32| quad(position(x, y, z), axis * (k * w), Y * (k * h));
    if diffuse {
        s.add(rect(0., 0., 0., 4.4, 2.7), [0.31, 0.36, 0.39], Matte, 0.);
        for (x, rgb) in [
            (-1.32, [50., 2., 1.]),
            (0., [2., 42., 7.]),
            (1.32, [1., 11., 55.]),
        ] {
            s.add(rect(x, 0.94, 1.12, 0.26, 0.12), rgb, Emit, 0.);
            s.add(ball(position(x, -0.11, 0.39), 0.35 * k), WHITE, Matte, 0.);
        }
    } else {
        s.add(rect(0., 0., 0., 4.5, 2.75), [0.024, 0.035, 0.052], Emit, 0.);
        for (y, pixels) in [(0.78, 2.), (0., 6.), (-0.78, 18.)] {
            let w = 6.4 * pixels / SIZE[0] as f32;
            for (x, rgb) in [
                (-1.26, [8., 0.08, 0.04]),
                (0., [0.05, 8., 0.12]),
                (1.26, [0.08, 0.34, 8.]),
            ] {
                s.add(rect(x, y, 0.008, w, w), rgb, Emit, 0.);
            }
        }
    }
}

// H24. A camera-only mirror turns the primary ray around. The two plates
// behind the camera see the same field without reflecting the mirror again.
// The polished plate is a radiometric control for the rough one.
fn white_furnaces(out: &mut Vec<Case>) {
    for (name, sky) in [("furnace_sky", true), ("furnace_mesh", false)] {
        let mut s = Case::new(name);
        s.panel([0.; 3], 7., 4., [1.; 3], Metal);
        s.objects[0].camera_only = true;
        for (x, roughness) in [(-3.1, 0.), (3.1, 0.35)] {
            s.add(
                quad(vec3(x, 0., 5.5), 5.45 * X, -5.45 * Y),
                [1.; 3],
                Metal,
                roughness,
            );
        }
        s.add(quad(5.6 * Z, 15. * X, -9. * Y), [0.; 3], Matte, 0.);
        if sky {
            s.sky = [1.; 3];
        } else {
            s.panel([0., 0., -0.5], 160., 160., [1.; 3], Emit);
        }
        out.push(s);
    }
}

fn mirrors(out: &mut Vec<Case>) {
    for (diffuse, names) in [
        (false, ["diodes", "mirror", "double"]),
        (true, ["shell", "mirror_shell", "double_shell"]),
    ] {
        for (depth, name) in names.into_iter().enumerate() {
            let mut s = Case::new(name);
            chart(&mut s, depth, diffuse);
            out.push(s);
        }
    }
    for name in ["pan", "cut"] {
        let mut s = Case::new(name);
        chart(&mut s, 1, false);
        s.shift = 1.08;
        s.cut = name == "cut";
        out.push(s);
    }
    let mut s = Case::new("rough");
    for (i, r) in [0., 0.12, 0.26, 0.44, 0.63].into_iter().enumerate() {
        s.add(
            quad((i as f32 - 2.) * 1.12 * X, 1.08 * X, 3. * Y),
            [0.92, 0.72, 0.32],
            Metal,
            r,
        );
    }
    s.panel([0., 0., 5.5], 14., 0.57, [2.; 3], Emit);
    s.panel([0., 1.7, 5.5], 14., 0.16, [0.45, 0.7, 2.], Emit);
    out.push(s);
}

// H26. A downward view across several world-space probe scales. Sunlight
// arrives from below. It lights the two distant ceiling panels equally
// through the camera-only floor. Their green reflectance is identical.
fn distant_diffuse(out: &mut Vec<Case>) {
    let mut s = Case::new("indirect_far_field");
    s.pitch = -0.36;
    s.add(quad(-1.15 * Y, 300. * X, -300. * Z), WHITE, Matte, 0.);
    s.objects[0].camera_only = true;
    for (side, rgb) in [(-1., [0.79, 0.50, 0.21]), (1., [0.21, 0.50, 0.79])] {
        s.add(
            quad(512. * side * X + 32. * Y, 1024. * X, 2048. * Z),
            rgb,
            Matte,
            0.,
        );
    }
    s.sun(Y.to_array(), [PI; 3]);
    out.push(s);
}

fn indirect(out: &mut Vec<Case>) {
    for name in ["room", "bounce"] {
        let mut s = Case::new(name);
        s.panel([0., 0., -0.8], 4.2, 2.8, WHITE, Matte);
        for (side, color) in [(-1., RED), (1., GREEN)] {
            s.add(
                quad(vec3(side * 2.1, 0., 0.35), Z * 2.3 * side, Y * 2.8),
                color,
                Matte,
                0.,
            );
            s.add(
                quad(vec3(0., side * 1.4, 0.35), X * 4.2, Z * 2.3 * side),
                WHITE,
                Matte,
                0.,
            );
        }
        s.add(
            quad(vec3(0., 1.38, 0.18), X * 1.25, Z * 0.78),
            [12.; 3],
            Emit,
            0.,
        );
        if name == "bounce" {
            s.add(
                block(vec3(0., 0.8, 0.17), vec3(2.45, 0.1, 1.85)),
                BLACK,
                Matte,
                0.,
            );
        } else {
            s.add(
                block(vec3(-0.93, -0.9, 0.38), vec3(0.82, 1., 0.8)),
                WHITE,
                Matte,
                0.,
            );
            s.add(ball(vec3(0.8, -0.77, 0.), 0.63), WHITE, Matte, 0.);
        }
        out.push(s);
    }
}

fn thin_sheet_mesh_light(out: &mut Vec<Case>) {
    let mut s = Case::new("thin_sheet_mesh_light");
    s.eye = [0., 0.34, 5.];
    s.pitch = -0.29;
    s.sky = [0.012; 3];
    s.add(quad(-1.02 * Y, 9. * X, -8. * Z), [0.55; 3], Matte, 0.);
    s.add(
        quad(vec3(-0.25, 0.05, -0.1), 2.4 * X, -1.5 * Z),
        [0.84, 0.87, 0.9],
        Sheet,
        0.,
    );
    s.add(
        quad(vec3(-0.48, 1.2, -0.38), 0.13 * X, 0.15 * Z),
        [250., 170., 90.],
        Emit,
        0.,
    );
    out.push(s);
}

fn indirect_curb_mesh_reflection(out: &mut Vec<Case>) {
    // The ideal panel isolates rare reflected emitter hits. The rough
    // control also has a continuous GGX light connection.
    for (name, roughness) in [
        ("indirect_curb_mesh_reflection", 0.075),
        ("indirect_curb_mirror_reflection", 0.),
    ] {
        let mut s = Case::new(name);
        s.eye = [0., 0.45, 5.8];
        s.pitch = -0.26;
        s.sky = [0.014; 3];
        s.add(quad(-Y, 10. * X, -9. * Z), [0.6; 3], Matte, 0.);
        s.add(
            block(vec3(0.65, -0.92, 0.), vec3(0.32, 0.16, 5.2)),
            [0.6; 3],
            Matte,
            0.,
        );
        s.add(
            quad(vec3(0.31, -0.23, -2.6), 1.8 * X, 0.7 * (Y - 0.19 * Z)),
            [0.8; 3],
            Metal,
            roughness,
        );
        // The baffle blocks the small lamp from the curb without blocking
        // the longer reflected path through the tilted panel.
        s.add(
            quad(vec3(0.86, 1.5, 1.15), 1.7 * X, 1.05 * Z),
            BLACK,
            Matte,
            0.,
        );
        s.add(
            quad(vec3(0.86, 2.33, 1.3), 0.15 * X, 0.15 * Z),
            [16., 390., 62.],
            Emit,
            0.,
        );
        out.push(s);
    }
}

fn mesh_lights(out: &mut Vec<Case>) {
    // Only mesh ownership changes. Both cases have ten disjoint patches
    // with identical area, power, winding and tessellation.
    for name in ["separate", "merged"] {
        let mut s = Case::new(name);
        s.panel([0.; 3], 6., 3.42, [0.47, 0.5, 0.6], Matte);
        let mut g = Geometry::default();
        for i in 0..10 {
            let c = vec3(
                ((i % 5) as f32 - 2.) * 1.03,
                ((i / 5) as f32 - 0.5) * 1.52,
                0.28,
            );
            for u in 0..8 {
                for v in 0..8 {
                    let offset = vec3((u as f32 - 3.5) * 0.024, (v as f32 - 3.5) * 0.016, 0.);
                    g.face(c + offset, 0.024 * X, -0.016 * Y);
                }
            }
            if name == "separate" || i == 9 {
                s.add(std::mem::take(&mut g), [9., 6., 3.], Emit, 0.);
            }
        }
        out.push(s);
    }

    let mut s = Case::new("textured_mesh_light");
    s.sky = [0.012; 3];
    s.panel([0., 0., -0.05], 7., 4.3, [0.62; 3], Matte);
    s.panel([-0.89, 0., 0.], 1.65, 2.55, [1.; 3], Metal);
    s.add(quad(-1.42 * Y, 7. * X, -6. * Z), [0.66; 3], Matte, 0.);
    s.add(
        quad(vec3(-1.35, 0.47, 1.8), 1.23 * X, -1.12 * Y),
        [13.; 3],
        Emit,
        0.,
    );
    // D69. The same luminance pattern drives the visible surface and direct light.
    s.textures.push(FixtureTexture {
        size: [8, 8],
        rgba: (0..64)
            .map(|i| match (i % 8, i / 8) {
                (1..=2, 1..=6) => [255, 105, 0, 255],
                (5..=6, 3..=6) | (4..=6, 2) => [0, 192, 255, 255],
                _ => [0, 0, 0, 255],
            })
            .collect(),
    });
    if let Some(light) = s.objects.last_mut() {
        light.map = Some(FixtureMap {
            image: 0,
            kind: TextureKind::Emissive,
        });
    }
    s.add(
        block(vec3(0.0, -0.8, 1.), vec3(0.12, 1.2, 0.21)),
        [0.28; 3],
        Matte,
        0.,
    );
    out.push(s);
}

fn normal_mapping(out: &mut Vec<Case>) {
    let mut s = Case::new("mirrored_uv_normal");
    s.sky = [0.04; 3];
    // D69. A directionally asymmetric normal pattern exposes a flipped frame.
    s.textures.push(FixtureTexture {
        size: [8, 8],
        rgba: (0..64)
            .map(|i| match (i % 8, i / 8) {
                (1..=3, 1..=6) => [207, 157, 223, 255],
                (4..=6, 3..=6) => [61, 187, 220, 255],
                _ => [128, 128, 255, 255],
            })
            .collect(),
    });
    s.panel([0., 0., -0.27], 7., 4.2, [0.14, 0.15, 0.17], Matte);
    for (x, mirrored) in [(-1.32, false), (1.32, true)] {
        let mut geometry = quad(vec3(x, 0., 0.), 2.31 * X, 2.55 * Y);
        if mirrored {
            for uv in &mut geometry.texcoords {
                uv[0] = 1. - uv[0];
            }
        }
        s.add(geometry, [0.61, 0.62, 0.64], Metal, 0.31);
        if let Some(panel) = s.objects.last_mut() {
            let sign = if mirrored { -1. } else { 1. };
            panel.tangent = Some([sign, 0., 0., sign]);
            panel.map = Some(FixtureMap {
                image: 0,
                kind: TextureKind::Normal,
            });
        }
    }
    s.add(
        quad(vec3(1.9, 1.7, 2.15), 0.75 * X, -1.5 * Y),
        [5.5; 3],
        Emit,
        0.,
    );
    out.push(s);
}

fn environment_lighting(out: &mut Vec<Case>) {
    // D71. A small, bright region tests both directional sampling and reflections.
    let mut s = Case::new("hdr_spot");
    s.eye[1] = 0.32;
    s.pitch = -0.12;
    s.sky = [0.038, 0.058, 0.095];
    s.hdr = Some(HdrSpot {
        size: [256, 128],
        origin: [26, 37],
        extent: [4, 4],
        radiance: [160., 105., 62.],
    });
    s.add(quad(-1.12 * Y, 13. * X, -11. * Z), [0.58; 3], Matte, 0.);
    s.add(ball(vec3(-1.35, -0.22, 0.), 0.89), [0.91; 3], Metal, 0.12);
    s.add(ball(vec3(1.0, -0.33, 0.17), 0.78), [0.68; 3], Matte, 0.);
    s.add(
        block(vec3(1.98, -0.23, -0.88), vec3(0.14, 1.78, 0.22)),
        [0.19, 0.26, 0.35],
        Matte,
        0.,
    );
    out.push(s);

    let mut s = Case::new("sky_bounce_behind_screen");
    s.eye = [0., 0.14, 6.];
    s.pitch = -0.28;
    s.sky = [0.025, 0.036, 0.052];
    s.hdr = Some(HdrSpot {
        size: [1024, 512],
        origin: [1, 226],
        extent: [4, 3],
        radiance: [20_700., 9070., 160.],
    });
    s.add(quad(-1.02 * Y, 18. * X, -18. * Z), [0.58; 3], Matte, 0.);
    // The low sun reaches a small glossy panel while the opposite screen
    // keeps direct skylight out of its footprint on the floor.
    s.add(
        quad(vec3(-2.8, -0.21, 0.72), 0.92 * Y, 1.3 * Z),
        [0.76; 3],
        Metal,
        0.13,
    );
    s.add(
        quad(vec3(2.2, -0.27, -0.6), 1.5 * Y, 7.8 * Z),
        BLACK,
        Matte,
        0.,
    );
    s.add(
        quad(vec3(2.42, -0.1, -0.6), 0.27 * Y, 0.38 * Z),
        [50., 75., 110.],
        Emit,
        0.,
    );
    out.push(s);
}

fn deformation(out: &mut Vec<Case>) {
    // D72. One deforming object supplies the camera, shadow and mirror paths.
    let mut s = Case::new("skinned_mirror_shadow");
    s.capture_step = Some(6);
    s.eye[1] = 0.45;
    s.pitch = -0.10;
    s.sky = [0.045, 0.058, 0.074];
    s.panel([0., 0., -0.05], 7., 4.4, [0.25, 0.30, 0.38], Matte);
    s.panel([-0.45, 0., 0.], 3.65, 2.68, [0.91; 3], Metal);
    s.add(quad(-1.36 * Y, 10. * X, -8. * Z), [0.54; 3], Matte, 0.);
    let center = vec3(-0.76, -0.13, 1.26);
    let mut figure = ball(center, 0.37);
    let mut joint_weights = Vec::with_capacity(figure.vertices.len());
    for vertex in &mut figure.vertices {
        vertex[1] = center.y + 3.1 * (vertex[1] - center.y);
        let normal = vec3(vertex[3], vertex[4] / 3.1, vertex[5]).normalize();
        vertex[3..].copy_from_slice(&normal.to_array());
        joint_weights.push(((vertex[1] - center.y + 0.45) / 0.90).clamp(0., 1.));
    }
    s.add(figure, [0.06, 0.53, 0.38], Matte, 0.);
    if let Some(figure) = s.objects.last_mut() {
        figure.skin = Some(SkinFixture {
            pivot: center.to_array(),
            angle: -0.93,
            joint_weights,
        });
    }
    s.add(
        quad(vec3(1.4, 2.0, 1.42), 0.9 * X, 0.64 * Z),
        [21., 19., 15.],
        Emit,
        0.,
    );
    out.push(s);

    // D73. Same camera and original reference through a screen-space budget change.
    let mut s = Case::new("geometry_lod_switch");
    s.capture_step = Some(4);
    s.lod_switch = Some(LodSwitch {
        frame: 32,
        tolerance: 96.,
    });
    s.eye[1] = 0.47;
    s.pitch = -0.14;
    s.sky = [0.032; 3];
    s.add(quad(-1.05 * Y, 12. * X, -8. * Z), [0.68; 3], Matte, 0.);
    s.panel([0., 0.06, -2.05], 9., 5.4, [0.41; 3], Matte);
    let center = vec3(-0.15, 0., 0.41);
    let radius = 0.93;
    s.add(ball(center, radius), [0.31, 0.45, 0.63], Matte, 0.);
    if let Some(object) = s.objects.last_mut() {
        object.coarse = Some(sphere(center, radius, 8));
    }
    s.point([-2.0, 2.15, 1.1], [14., 13., 11.]);
    out.push(s);
}

// The BC7 test uses constant blocks. Evaluate at the same block centers in
// Cycles and set the same binary alpha cutoff in both engines.
pub fn mask_alpha(x: u32, y: u32) -> bool {
    let u = (x as f32 + 0.5) / 16. - 1.;
    let v = (y as f32 + 0.5) / 16. - 1.;
    let leaf = u * u * 1.45 + v * v * 1.08 < 1.;
    let gap = (x + 2 * y) % 9 <= 2 && (x as i32 - 16).abs() > 1;
    leaf && !gap
}

fn foliage(out: &mut Vec<Case>) {
    for (name, light) in [
        ("leaf_front_light", [0., 0.7, 1.75]),
        ("leaf_back_light", [0., 0.7, -1.75]),
    ] {
        let mut s = Case::new(name);
        s.sky = [0.025; 3];
        for (x, kind) in [(-1.4, Matte), (1.4, Leaf)] {
            for i in -2..=2 {
                s.panel(
                    [x, i as f32 * 0.57, (i % 2) as f32 * 0.18],
                    2.1,
                    0.45,
                    GREEN,
                    kind,
                );
            }
        }
        s.point(light, [24., 22., 18.]);
        out.push(s);
    }
}

fn omm(out: &mut Vec<Case>) {
    for (name, reflected, step) in [
        ("omm_leaf_shadow", false, None),
        ("omm_leaf_reflection", true, None),
        ("omm_sweep_start", false, Some(0)),
        ("omm_sweep_mid", false, Some(3)),
        ("omm_sweep_end", false, Some(6)),
    ] {
        let mut s = Case::new(name);
        s.capture_step = step;
        if step.is_some() {
            s.shift = 0.84;
        }
        let z = if reflected { 8. } else { 0. };
        if reflected {
            s.panel([0.; 3], 6.45, 3.65, [1.; 3], Metal);
        }
        let d: f32 = if reflected { -4. } else { 2.5 };
        s.panel([0., 0., z - d.signum() * 1.1], 13., 8., [0.6; 3], Matte);
        // A set of repeated card UVs amortizes the two OMM charts.
        let scale = if reflected { 2.15 } else { 1. };
        let mut cards = Geometry::default();
        for row in 0..4 {
            for col in 0..4 {
                cards.face(
                    vec3(
                        (col as f32 - 1.5) * 1.27 * scale,
                        (row as f32 - 1.5) * 0.74 * scale,
                        z + ((row + col) % 2) as f32 * 0.14,
                    ),
                    1.22 * scale * X,
                    0.70 * scale * Y,
                );
            }
        }
        s.add(cards, GREEN, Mask, 0.);
        if step.is_some()
            && let Some(mask) = s.objects.last_mut()
        {
            mask.motion = [0.26, 0.11, 0.];
        }
        s.point([-1.25, 2.25, z + d], [37., 29., 18.]);
        s.sky = [0.085, 0.12, 0.18];
        out.push(s);
    }
}

fn vitrines(out: &mut Vec<Case>) {
    for (name, kind, rough) in [
        ("vitrine_open", None, 0.),
        ("vitrine_clear", Some(Solid), 0.),
        ("vitrine_clear_motion", Some(Solid), 0.),
        ("vitrine_frosted", Some(Solid), 0.27),
        ("vitrine_water", Some(Water), 0.065),
        ("vitrine_liquid_glass", Some(Solid), 0.045),
    ] {
        let mut s = Case::new(name);
        s.sky = [0.046, 0.053, 0.078];
        s.panel([0., 0., -0.9], 5.4, 3.25, [0.055, 0.2, 0.24], Matte);
        s.add(
            block(vec3(0., -0.96, 0.), vec3(4.6, 0.16, 1.7)),
            [0.5; 3],
            Matte,
            0.,
        );
        for (x, color) in [(-1.28, RED), (0., WHITE), (1.28, BLUE)] {
            s.add(ball(vec3(x, -0.34, 0.), 0.51), color, Matte, 0.);
            s.add(
                quad(vec3(x, 0.98, 0.05), 0.58 * X, 0.58 * Z),
                [5.6, 4.9, 4.4],
                Emit,
                0.,
            );
        }
        if let Some(kind) = kind {
            let (y, size) = if matches!(kind, Water) {
                (-0.36, vec3(4.12, 1.51, 1.45))
            } else {
                (0., vec3(4.18, 2.66, 1.48))
            };
            let geometry = if name == "vitrine_liquid_glass" {
                rippled_glass(size)
            } else {
                block(vec3(0., y, 0.), size)
            };
            s.add(geometry, [1.; 3], kind, rough);
        }
        if name == "vitrine_clear_motion" {
            s.shift = 0.48;
            s.travel = -0.35;
            s.objects[2].motion = [0.22, 0.08, 0.];
        }
        let height = if name == "vitrine_water" { 0.28 } else { 1.3 };
        s.panel([1.05, height, 5.5], 2.5, 0.12, [3., 2., 0.8], Emit);
        out.push(s);
    }
}

// H58. The same rough pane resolves an emitter edge and a matte silhouette.
fn frosted_receiver_edges(out: &mut Vec<Case>) {
    let mut scene = Case::new("frosted_receiver_edges");
    scene.sky = [0.046, 0.053, 0.078];
    scene.panel([0., 0., -0.9], 3.8, 2.7, [0.055, 0.2, 0.24], Matte);
    scene.add(ball(vec3(0., -0.34, 0.), 0.51), WHITE, Matte, 0.);
    scene.add(
        quad(vec3(0., 0.98, 0.05), 0.58 * X, 0.58 * Z),
        [5.6, 4.9, 4.4],
        Emit,
        0.,
    );
    scene.add(
        block(vec3(0., 0., 0.), vec3(3.1, 2.66, 1.48)),
        [1.; 3],
        Solid,
        0.27,
    );
    out.push(scene);
}

// H59. The camera can see the light directly and along paths reflected
// at the sides of the closed dielectric.
fn frosted_internal_emitter(out: &mut Vec<Case>) {
    let mut scene = Case::new("frosted_internal_emitter");
    scene.sky = [0.046, 0.053, 0.078];
    scene.add(
        quad(vec3(0.24, 0.68, 0.05), 0.58 * X, 0.58 * Z),
        [5.6, 4.9, 4.4],
        Emit,
        0.,
    );
    scene.add(
        block(vec3(0., 0., 0.), vec3(3.1, 2.66, 1.48)),
        [1.; 3],
        Solid,
        0.27,
    );
    out.push(scene);
}

// H53. Isolate the underwater silhouette and contact shadow from the
// neighboring balls, multiple emitters and curved dielectric surfaces.
fn water_receiver_edge(out: &mut Vec<Case>) {
    let mut scene = Case::new("water_receiver_edge");
    scene.sky = [0.046, 0.053, 0.078];
    scene.panel([0., 0., -0.9], 3.8, 2.7, [0.055, 0.2, 0.24], Matte);
    scene.add(
        block(vec3(0., -0.96, 0.), vec3(3.1, 0.16, 1.7)),
        [0.5; 3],
        Matte,
        0.,
    );
    scene.add(ball(vec3(0., -0.34, 0.), 0.51), WHITE, Matte, 0.);
    scene.add(
        quad(vec3(0.31, 0.98, 0.05), 0.58 * X, 0.58 * Z),
        [5.6, 4.9, 4.4],
        Emit,
        0.,
    );
    scene.add(
        block(vec3(0., -0.36, 0.), vec3(2.8, 1.51, 1.45)),
        [1.; 3],
        Water,
        0.065,
    );
    out.push(scene);
}

// H54. One finite area light illuminates the matte surfaces through a
// rippled closed interface. Keep the wall and sphere in the same light field.
fn liquid_glass_emitter(out: &mut Vec<Case>) {
    let mut scene = Case::new("liquid_glass_emitter");
    scene.panel([0., 0., -0.9], 4.1, 2.65, [0.055, 0.2, 0.24], Matte);
    scene.add(ball(vec3(-0.32, -0.34, 0.), 0.51), WHITE, Matte, 0.);
    scene.add(
        quad(vec3(0.36, 1.48, 0.04), 0.58 * X, 0.58 * Z),
        [5.6, 4.9, 4.4],
        Emit,
        0.,
    );
    scene.add(rippled_glass(vec3(3.1, 2.66, 1.48)), [1.; 3], Solid, 0.045);
    out.push(scene);
}

fn refraction_reconstruction(out: &mut Vec<Case>) {
    // H41. A moving view across one smooth pane makes the white receiver
    // and the pane disagree in screen motion. The shelf and back panel
    // provide the occlusion edges visible beside the sphere.
    let mut sphere = Case::new("refraction_white_sphere_motion");
    sphere.shift = 0.48;
    sphere.travel = -0.35;
    sphere.sky = [0.046, 0.053, 0.078];
    sphere.panel([0., 0., -0.9], 5.4, 3.25, [0.055, 0.2, 0.24], Matte);
    sphere.add(
        block(vec3(0., -0.96, 0.), vec3(4.6, 0.16, 1.7)),
        [0.5; 3],
        Matte,
        0.,
    );
    sphere.add(ball(vec3(0.22, -0.42, 0.), 0.51), WHITE, Matte, 0.);
    sphere.objects[2].motion = [-0.22, 0.08, 0.];
    sphere.add(
        quad(vec3(0., 0.98, 0.05), 0.58 * X, 0.58 * Z),
        [5.6, 4.9, 4.4],
        Emit,
        0.,
    );
    sphere.add(
        block(Vec3::ZERO, vec3(4.18, 2.66, 1.48)),
        [1.; 3],
        Solid,
        0.,
    );
    out.push(sphere);

    // H41. Stop between the front faces of the glass and water. A
    // background seam passes the blue sphere and shares the transmitted
    // signal with its stochastic return from an internal reflection.
    let mut stripe = Case::new("refraction_water_backdrop_stripe");
    stripe.capture_step = Some(5);
    stripe.travel = -4.8;
    stripe.sky = [0.09, 0.15, 0.22];
    stripe.add(block(Vec3::ZERO, vec3(4.8, 3.1, 2.2)), [1.; 3], Solid, 0.);
    stripe.add(
        block(Vec3::ZERO, vec3(4.58, 2.90, 1.86)),
        [1.; 3],
        Water,
        0.,
    );
    stripe.add(ball(vec3(0.54, -0.1, -0.52), 0.20), BLUE, Matte, 0.);
    stripe.panel([0.53, 0., -1.74], 0.48, 2.55, [0.14, 0.33, 0.51], Emit);
    stripe.panel([1.06, 0., -1.74], 0.48, 2.55, [0.55, 0.72, 0.88], Emit);
    stripe.point([0., 0.55, -0.36], [2.2, 2., 1.8]);
    out.push(stripe);
}

fn nested_water(out: &mut Vec<Case>) {
    for (name, step) in [
        ("water_entry_air", 0),
        ("water_entry_wall", 5),
        ("water_entry_submerged", 6),
    ] {
        let mut s = Case::new(name);
        s.capture_step = Some(step);
        s.travel = -4.8;
        s.sky = [0.09, 0.15, 0.22];
        s.add(block(Vec3::ZERO, vec3(4.8, 3.1, 2.2)), [1.; 3], Solid, 0.);
        s.add(
            block(Vec3::ZERO, vec3(4.58, 2.90, 1.86)),
            [1.; 3],
            Water,
            0.,
        );
        for (x, rgb) in [(-0.54, RED), (0., WHITE), (0.54, BLUE)] {
            s.add(ball(vec3(x, -0.1, -0.52), 0.20), rgb, Matte, 0.);
        }
        for i in -4..=4 {
            s.panel(
                [i as f32 * 0.53, 0., -1.74],
                0.48,
                2.55,
                if i % 2 == 0 {
                    [0.55, 0.72, 0.88]
                } else {
                    [0.14, 0.33, 0.51]
                },
                Emit,
            );
        }
        s.point([0., 0.55, -0.36], [2.2, 2., 1.8]);
        out.push(s);
    }

    let mut total = Case::new("water_total_internal");
    total.pitch = 0.64;
    total.add(block(Vec3::ZERO, vec3(22., 2.4, 25.)), [1.; 3], Water, 0.);
    for i in -4..=4 {
        let x = i as f32 * 1.2;
        total.add(
            quad(vec3(x, 2.25, 3.), 0.90 * X, 12. * Z),
            [0.22, 0.55, 0.95],
            Emit,
            0.,
        );
        total.add(
            quad(vec3(x, -1.0, 1.), 0.64 * X, -15. * Z),
            [0.94, 0.28, 0.07],
            Emit,
            0.,
        );
    }
    out.push(total);

    let mut s = Case::new("glass_caustic");
    s.caustics = true;
    s.sky = [0.012; 3];
    s.add(quad(-0.98 * Y, 9. * X, -6. * Z), [0.62; 3], Matte, 0.);
    s.add(ball(vec3(0., -0.29, 0.), 0.61), [1.; 3], Solid, 0.);
    s.add(
        quad(vec3(-0.92, 1.0, 0.2), 0.32 * X, 0.30 * Z),
        [22., 20., 16.],
        Emit,
        0.,
    );
    s.point([-0.85, 1.07, 0.26], [8., 6.5, 4.5]);
    out.push(s);
}

fn glass_optics(out: &mut Vec<Case>) {
    for (name, dispersion) in [("glass_prism", 0.), ("glass_dispersion", 0.08)] {
        let mut s = Case::new(name);
        s.panel([0., 0., -1.8], 7.4, 4.8, [0.016; 3], Emit);
        for i in -10..=10 {
            s.panel([i as f32 * 0.43, 0., -1.795], 0.035, 4.8, [1.5; 3], Emit);
        }
        let mut wedge = block(Vec3::ZERO, vec3(3.15, 2.35, 0.91));
        for face in wedge.vertices.as_chunks_mut::<4>().0 {
            for vertex in &mut *face {
                if vertex[2] > 0. {
                    vertex[2] += 0.25 * vertex[0];
                }
            }
            let p = |i: usize| vec3(face[i][0], face[i][1], face[i][2]);
            let normal = (p(1) - p(0)).cross(p(2) - p(0)).normalize().to_array();
            for vertex in face {
                vertex[3..].copy_from_slice(&normal);
            }
        }
        s.add(wedge, [1.; 3], Solid, 0.);
        if let Some(glass) = s.objects.last_mut() {
            glass.dispersion = dispersion;
        }
        out.push(s);
    }
    let mut s = Case::new("glass_absorption_depth");
    s.panel([0., 0., -1.34], 7., 4.2, [0.9; 3], Emit);
    for (x, depth) in [(-1.63, 0.18), (0., 0.50), (1.63, 1.1)] {
        s.add(
            block(vec3(x, 0., 0.), vec3(1.24, 2.55, depth)),
            [1.; 3],
            Absorb,
            0.,
        );
    }
    out.push(s);

    let mut s = Case::new("glass_dispersion_caustic");
    s.eye = [2.5, 2.6, 5.4];
    s.fov = 0.67;
    s.pitch = -0.48;
    s.yaw = 0.34;
    s.caustics = true;
    s.sky = [0.006; 3];
    s.add(quad(-0.86 * Y, 10. * X, -12. * Z), [0.67; 3], Matte, 0.);
    s.panel([0., 0.35, -2.5], 10., 5., [0.22; 3], Matte);
    add_dispersive_prism(&mut s);
    // A slit between two opaque baffles limits light incident on the prism.
    for (y, height) in [(-0.28, 1.20), (0.82, 0.90)] {
        s.add(
            block(vec3(-1.19, y, 0.), vec3(0.10, height, 1.85)),
            BLACK,
            Matte,
            0.,
        );
    }
    s.add(
        quad(vec3(-2.25, 0.345, 0.), 0.055 * Y, 0.80 * Z),
        [800.; 3],
        Emit,
        0.,
    );
    out.push(s);
}

fn add_dispersive_prism(s: &mut Case) {
    let triangle = [
        vec3(-0.88, -0.79, 0.),
        vec3(0.88, -0.79, 0.),
        vec3(0., 1.07, 0.),
    ];
    let mut prism = Geometry::default();
    for sign in [1., -1.] {
        let start = prism.vertices.len() as u32;
        for p in triangle {
            prism.vertex(p + sign * 0.52 * Z, sign * Z);
        }
        let winding = if sign > 0. { [0, 1, 2] } else { [0, 2, 1] };
        prism.indices.extend(winding.map(|i| i + start));
    }
    for (a, b) in triangle
        .into_iter()
        .zip(triangle.into_iter().cycle().skip(1))
    {
        prism.face(0.5 * (a + b), b - a, 1.04 * Z);
    }
    s.add(prism, [1.; 3], Solid, 0.);
    if let Some(glass) = s.objects.last_mut() {
        glass.abbe = Some(12.);
    }
}

fn glass_dispersion_internal_reflection(out: &mut Vec<Case>) {
    let mut s = Case::new("glass_dispersion_internal_reflection");
    s.eye = [2.5, 2.6, 5.4];
    s.fov = 0.67;
    s.pitch = -0.48;
    s.yaw = 0.34;
    s.caustics = true;
    s.sky = [0.003; 3];
    s.add(quad(-0.86 * Y, 10. * X, -12. * Z), [0.67; 3], Matte, 0.);
    add_dispersive_prism(&mut s);
    // An off-axis slit sends light towards the closed prism's end face.
    // The internal return reaches a separate part of the matte floor.
    let [bottom, top, left, right] = [0.31, 0.38, 0.085, 0.175];
    let mut stop = Geometry::default();
    for (y0, y1, z0, z1) in [
        (-0.86, bottom, -1.3, 1.3),
        (top, 1.2, -1.3, 1.3),
        (bottom, top, -1.3, left),
        (bottom, top, right, 1.3),
    ] {
        stop.face(
            vec3(-1.19, (y0 + y1) * 0.5, (z0 + z1) * 0.5),
            (y1 - y0) * Y,
            (z1 - z0) * Z,
        );
    }
    s.add(stop, BLACK, Matte, 0.);
    s.add(
        quad(vec3(-2.25, 0.345, -0.33), 0.07 * Y, 0.18 * Z),
        [800.; 3],
        Emit,
        0.,
    );
    out.push(s);
}

fn moving_mirror(out: &mut Vec<Case>) {
    for (name, step) in [
        ("mirror_object_start", 0),
        ("mirror_object_mid", 3),
        ("mirror_object_end", 6),
    ] {
        let mut s = Case::new(name);
        s.capture_step = Some(step);
        s.sky = [0.14, 0.18, 0.24];
        s.panel([0.; 3], 6.5, 3.62, [1.; 3], Metal);
        s.panel([0., 0., 10.], 15.5, 9.6, [0.13, 0.24, 0.32], Matte);
        for i in -9..=9 {
            s.panel([i as f32 * 0.8, 0., 9.95], 0.04, 9.6, [0.52; 3], Emit);
        }
        s.add(
            ball(vec3(-2.0, -0.13, 8.6), 0.85),
            [0.81, 0.21, 0.045],
            Matte,
            0.,
        );
        if let Some(object) = s.objects.last_mut() {
            object.motion = [4.0, 0.16, 0.];
        }
        s.point([-2., 1.6, 5.5], [28., 22., 14.]);
        out.push(s);
    }

    // D70. Thin foreground geometry reveals previously invalid mirror history.
    let mut s = Case::new("mirror_rail_disocclusion");
    s.capture_step = Some(6);
    s.sky = [0.06; 3];
    s.panel([0., 0., -0.03], 7.3, 4.1, [0.37, 0.29, 0.25], Matte);
    s.panel([-0.51, 0., 0.], 2.81, 2.52, [1.; 3], Metal);
    s.panel([0., 0., 9.5], 16., 10., [0.1, 0.22, 0.37], Matte);
    for i in -8..=8 {
        s.panel(
            [i as f32 * 0.73, 0., 9.48],
            0.06,
            9.,
            [0.9, 0.70, 0.45],
            Emit,
        );
    }
    for i in -3..=3 {
        s.add(
            block(
                vec3(-0.28 + i as f32 * 0.075, 0., 1.7),
                vec3(0.014, 1.9, 0.04),
            ),
            [0.13, 0.20, 0.14],
            Matte,
            0.,
        );
        if let Some(rail) = s.objects.last_mut() {
            rail.motion = [0.88, 0., 0.];
        }
    }
    s.point([0., 2.0, 3.5], [7.0; 3]);
    out.push(s);
}

fn indirect_leak(out: &mut Vec<Case>) {
    let mut s = Case::new("indirect_wall_leak");
    s.panel([0., 0., -1.], 8.2, 4.3, [0.62; 3], Matte);
    s.add(quad(-1.45 * Y, 9.5 * X, -10.0 * Z), [0.66; 3], Matte, 0.);
    s.add(quad(1.47 * Y, 9.5 * X, 10.0 * Z), [0.66; 3], Matte, 0.);
    s.add(
        block(vec3(0., 0., 1.2), vec3(0.16, 2.92, 4.7)),
        [0.32; 3],
        Matte,
        0.,
    );
    s.add(
        quad(vec3(-1.25, 0.35, 0.), 2.0 * X, -1.6 * Z),
        [0.78, 0.035, 0.055],
        Matte,
        0.,
    );
    s.point([-1.2, 0.2, -0.5], [17., 9., 4.]);
    // A wide common reflection outside the wall should not masquerade as a seam.
    s.sky = [0.001; 3];
    out.push(s);
}

fn atmosphere(out: &mut Vec<Case>) {
    for (name, sun, aerosols, z_up) in [
        ("atmosphere_day", [0.94, 0.29, -0.23], 1., true),
        ("atmosphere_haze", [0.94, 0.06, -0.23], 4., true),
        ("atmosphere_horizon", [0.23, 0.17, -0.94], 1., false),
    ] {
        let mut s = Case::new(name);
        s.scenery = Some(Sky {
            sun,
            aerosols,
            z_up,
            backdrop: z_up.then_some([0.23, sun[1], -0.94]),
        });
        s.add(
            quad(-1.15 * Y, 300. * X, -300. * Z),
            [0.09, 0.12, 0.15],
            Matte,
            0.,
        );
        s.add(ball(vec3(-0.84, -0.34, 0.), 0.65), [0.72; 3], Metal, 0.11);
        s.add(ball(vec3(0.84, -0.34, 0.), 0.65), [0.32; 3], Matte, 0.);
        out.push(s);
    }
}

fn volume(out: &mut Vec<Case>) {
    for name in ["fog_clear", "fog_beams", "fog_soft_shadow"] {
        let mut s = Case::new(name);
        s.panel([0., 0., -4.], 15., 11., [0.012; 3], Matte);
        for x in [-2.2, 0., 2.2] {
            s.add(
                block(vec3(x, 1.25, -0.4), vec3(0.56, 1.9, 0.3)),
                [0.02; 3],
                Matte,
                0.,
            );
        }
        s.add(quad(-1.12 * Y, 16. * X, -14. * Z), [0.038; 3], Matte, 0.);
        s.panel([0., 2.45, -1.65], 1.05, 0.22, [16., 13., 9.], Emit);
        if name == "fog_soft_shadow" {
            s.add(
                quad(vec3(-2.6, 1.8, -1.95), 1.02 * X, 0.7 * Z),
                [20., 13., 9.],
                Emit,
                0.,
            );
        } else {
            s.spot([-2.7, 1.9, -1.6], [0.87, -0.55, 0.11], [35., 25., 12.]);
            s.spot([2.3, 1.72, -2.3], [-0.86, -0.47, 0.25], [8., 16., 26.]);
        }
        if name != "fog_clear" {
            s.add(
                block(vec3(0., 0.3, -0.6), vec3(12., 8., 9.)),
                [1.; 3],
                Mist,
                0.,
            );
        }
        out.push(s);
    }
}

type BuildCases = fn(&mut Vec<Case>);

pub const GROUPS: [(&str, BuildCases); 11] = [
    ("lighting", lighting),
    ("glass", |out| {
        windows(out);
        vitrines(out);
        frosted_receiver_edges(out);
        frosted_internal_emitter(out);
        water_receiver_edge(out);
        liquid_glass_emitter(out);
        refraction_reconstruction(out);
        nested_water(out);
        glass_optics(out);
        glass_dispersion_internal_reflection(out);
    }),
    ("mirrors", |out| {
        mirrors(out);
        moving_mirror(out);
        white_furnaces(out);
    }),
    ("indirect", |out| {
        indirect(out);
        mesh_lights(out);
        thin_sheet_mesh_light(out);
        indirect_curb_mesh_reflection(out);
        indirect_leak(out);
        distant_diffuse(out);
    }),
    ("materials", normal_mapping),
    ("environment", environment_lighting),
    ("geometry", deformation),
    ("foliage", foliage),
    ("omm", omm),
    ("atmosphere", atmosphere),
    ("volume", volume),
];

pub fn list(group: &str) -> Vec<Case> {
    let mut cases = Vec::new();
    for (name, build) in GROUPS {
        if group == "all" || group == name {
            build(&mut cases);
        }
    }
    cases
}
