//! Select and export diagnostic inputs from the current ray viewport.
use super::{NativeTexture, Renderer3D, Result, output};
use crate::scene3d::passes::path::inspect::{Probe, RayView};

impl Renderer3D {
    /// Select the next preview. This does not reset the camera or RR.
    /// Guide views require RR. Light layers require full-rate stratified Path
    /// with radiance caches and extra branches disabled.
    pub fn set_ray_view(&mut self, view: RayView) {
        if self.ray_view == view {
            return;
        }
        self.ray_view = view;
        if let Some(v) = &mut self.rays {
            v.view = view;
            v.probe = None;
            v.transport.set_layers(view.needs_light_layers());
        }
    }
    /// Synchronously copy a layer from the same frame, with its SDR preview.
    /// No paths are traced and no filter history is advanced. Use after the
    /// current frame retires and before submitting another frame or changing views.
    /// # Errors
    /// A light layer requires capture on that frame. RR planes need RR.
    pub fn capture_ray_view(&self, view: RayView) -> Result<(NativeTexture, Vec<[f32; 4]>)> {
        let v = self
            .rays
            .as_ref()
            .filter(|v| v.ready)
            .ok_or_else(|| super::invalid("no submitted frame"))?;
        let [w, h] = v.size;
        let ctx = &self.context;
        let preview = ctx.create_texture(w, h)?;
        let raw = self
            .ray_transport_output()
            .ok_or_else(|| super::invalid("missing path color"))?;
        let probe;
        let color = match view {
            RayView::Beauty => self
                .ray_output()
                .ok_or_else(|| super::invalid("missing final color"))?,
            RayView::Raw if v.film.input == v.size => raw,
            _ => {
                let input = source(view, &v.transport, &v.plugins)?;
                probe = Probe::new(ctx, v.size, view)?;
                for job in
                    super::record_passes(|jobs| probe.submit(ctx, raw, input, &preview, jobs))?
                {
                    job.wait()?;
                }
                &probe.image
            }
        };
        if !view.data() {
            for job in super::record_passes(|jobs| {
                output::submit(
                    &v.display,
                    ctx,
                    color,
                    v.settings.exposure,
                    &preview,
                    jobs,
                    false,
                )
            })? {
                job.wait()?;
            }
        }
        Ok((preview, super::SamplingDevice::new(ctx).read_f32(color)?))
    }
    /// Last successfully drawn view and its untonemapped RGBA32F values.
    /// The display-only mapping of normals, motion and depth is not exported.
    #[must_use]
    pub fn ray_view_output(&self) -> Option<(RayView, &NativeTexture)> {
        let v = self.rays.as_ref().filter(|v| v.ready)?;
        let image = match v.view {
            RayView::Beauty => self.ray_output()?,
            RayView::Raw => self.ray_transport_output()?,
            _ => &v.probe.as_ref()?.image,
        };
        Some((v.view, image))
    }
}

pub(super) fn source<'a>(
    view: RayView,
    transport: &'a super::GpuTransport,
    plugins: &'a super::Chain,
) -> Result<&'a NativeTexture> {
    if view == RayView::Raw {
        transport
            .output()
            .ok_or_else(|| super::invalid("missing raw lighting"))
    } else if view.needs_light_layers() {
        transport
            .layers()
            .ok_or_else(|| super::invalid("choose a light layer before capturing the frame"))
    } else {
        plugins
            .diagnostic_input(view)
            .ok_or_else(|| super::invalid("selected input requires active ray reconstruction"))
    }
}
