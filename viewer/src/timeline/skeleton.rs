//! Scene-only overlay. Keep solved local rotations transient so selecting a
//! joint and saving a scene cannot accidentally bake an IK preview.
use super::*;
use gfx_ui::lib::peniko::{
    Color,
    kurbo::{Circle, Point},
};
use glam::{Mat4, Vec2};
use tileink::{Canvas, SdfLineCap};
use tileink_runtime::{editor::gizmo::Projection, timeline::ik::TwoBoneIk};
impl Panel {
    pub(crate) fn bone_toggle(&self) -> Result<()> {
        self.flag("Skeleton".into(), self.bones.get(), |p, on| {
            p.bones.set(on);
            p.publish();
            p.inspect()
        })
    }
}
pub fn controller(s: &Studio) -> Option<&TwoBoneIk> {
    s.scene.world().get::<TwoBoneIk>(s.scene.entity(s.selected))
}
fn chain(s: &Studio) -> Option<[usize; 3]> {
    let [a, b, c] = controller(s)?.chain(s.scene.world(), s.scene.entity(s.selected))?;
    Some([
        s.scene.index_of(a)?,
        s.scene.index_of(b)?,
        s.scene.index_of(c)?,
    ])
}
pub fn preview(s: &Studio) -> Option<[(usize, Transform); 2]> {
    let [root, mid, tip] = chain(s)?;
    let mut a = s.scene.pose(root);
    let mut b = s.scene.pose(mid);
    [a.rotation, b.rotation] = controller(s)?.solve(a, b, s.scene.pose(tip))?;
    Some([(root, a), (mid, b)])
}
pub fn draw(c: &mut Canvas, s: &Studio, size: Vec2) {
    let proj = Projection::new(s, size);
    let mut joints = std::collections::HashSet::new();
    for rig in &s.model.rigs {
        for skin in &rig.data.skins {
            joints.extend(skin.joints.iter().map(|j| j + rig.offset));
        }
    }
    let solved = preview(s);
    let selected = chain(s);
    let mut matrices = Vec::<Mat4>::with_capacity(s.scene.len());
    let point = |v: Vec2| Point::new(v.x.into(), v.y.into());
    let visible = s.scene.visibility();
    for (i, show) in visible.into_iter().enumerate() {
        let p = s.scene.parent(i);
        let local = solved
            .and_then(|a| a.into_iter().find(|(k, _)| *k == i))
            .map_or_else(|| s.scene.pose(i), |(_, t)| t);
        let m = p.map_or(Mat4::IDENTITY, |k| matrices[k]) * local.to_matrix();
        matrices.push(m);
        let Some(parent) = p else { continue };
        let guided = selected.is_some_and(|a| a[1..].contains(&i));
        if !show || (!guided && !joints.contains(&s.scene.object(i).source)) {
            continue;
        }
        if let (Some(a), Some(b)) = (
            proj.project(matrices[parent].w_axis.truncate()),
            proj.project(m.w_axis.truncate()),
        ) {
            let ink = if guided {
                Color::from_rgb8(255, 190, 94)
            } else {
                Color::from_rgb8(114, 237, 226)
            };
            let side = (b - a).normalize_or_zero().perp() * 4.;
            let center = a.lerp(b, 0.24);
            c.push_polyline(
                &[a, center + side, b, center - side, a].map(point),
                1.6,
                SdfLineCap::Round,
                ink,
            );
            for x in [a, b] {
                c.push_circle(Circle::new(point(x), 2.8), ink);
            }
        }
    }
}
