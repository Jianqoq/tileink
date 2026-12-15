//! Scene-only diagnostics. No game settings or saved assets are changed.
use super::*;
use tileink::scene3d::DebugView::*;
impl Panel {
    pub(super) fn gpu_views(&self, active: DebugView) -> Result<()> {
        self.section("GPU diagnostics")?;
        for row in [
            &[
                ("Output", Color),
                ("Base color", Albedo),
                ("Normals", Normals),
            ][..],
            &[
                ("Roughness", Roughness),
                ("Metal", Metallic),
                ("Depth", Depth),
            ],
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            &[
                ("Meshlets", Meshlets),
                ("LOD", GeometryLod),
                ("Pages", Residency),
            ],
            &[
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                ("Overdraw", Overdraw),
                ("Material cost", MaterialCost),
            ],
        ] {
            self.action_row(move |p, line| {
                for &(name, view) in row {
                    p.button(line, name, view == active, move |p| {
                        p.navigate(|s| {
                            s.reset_history();
                            s.settings.debug = view;
                        });
                        p.inspect()
                    })?;
                }
                Ok(())
            })?;
        }
        let legend = match active {
            Meshlets => "One color per visible cluster",
            GeometryLod => "Blue  Fine     ·     Red  Coarse (6+)",
            Residency => "Amber  Pinned     ·     Teal  Streamed",
            Overdraw => "Blue  1 sample     ·     Red  6+",
            MaterialCost => "Estimated work     ·     Blue to red",
            _ => return Ok(()),
        };
        self.caption(&self.inspector, State::new(legend.to_owned()))?;
        if active.geometry() {
            self.caption(
                &self.inspector,
                State::new("Stream preview   ·   Gray outside".to_owned()),
            )?;
        }
        Ok(())
    }
}
