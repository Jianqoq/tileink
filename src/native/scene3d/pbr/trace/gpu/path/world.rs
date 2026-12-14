//! Prepare the same lat-long radiance and wave fields as a live viewport.
//! All GPU resources belong to the export device, never the UI thread.
use super::{NativeContext, NativeError, NativeTexture, Vec3, invalid};
use crate::scene3d::pbr::{Atmosphere, EnvironmentMap, Ocean, ocean, sky};

#[derive(Clone, Copy, Default)]
pub struct PathWorld<'a> {
    /// Incoming environment radiance is scaled by `PathOptions::sky`.
    pub panorama: Option<&'a EnvironmentMap>,
    /// Atmosphere and top-of-atmosphere solar irradiance. Mutually exclusive with a panorama.
    pub atmosphere: Option<(Atmosphere, Vec3)>,
    pub clouds: crate::scene3d::pbr::CloudLayer,
    pub ocean: Ocean,
}

impl PathWorld<'_> {
    pub(super) fn prepare(
        self,
        ctx: &NativeContext,
        toward: Vec3,
    ) -> Result<(Option<NativeTexture>, Option<NativeTexture>), NativeError> {
        if !self.ocean.valid() || (self.panorama.is_some() && self.atmosphere.is_some()) {
            return Err(invalid("invalid ocean or conflicting environment sources"));
        }
        let environment = if let Some((atmosphere, intensity)) = self.atmosphere {
            if !self.clouds.valid()
                || !atmosphere.valid()
                || intensity
                    .to_array()
                    .iter()
                    .any(|v| !(0.0..=65504.).contains(v))
            {
                return Err(invalid("invalid path atmosphere or irradiance"));
            }
            let mut cache = sky::Cache::new(ctx)?;
            if let Some(submission) = cache.update(
                ctx,
                sky::Key {
                    clouds: self.clouds,
                    atmosphere,
                    toward,
                    intensity,
                },
                None,
                false,
            )? {
                submission.wait()?;
            }
            Some(cache.map)
        } else if let Some(map) = self.panorama {
            let (environment, upload) = map.upload(ctx)?;
            upload.wait()?;
            Some(environment.0)
        } else {
            None
        };
        let surface = if self.ocean.enabled {
            let mut field = ocean::Field::new(ctx)?;
            if let Some(submission) = field.update(ctx, self.ocean)? {
                submission.wait()?;
            }
            Some(field.surface)
        } else {
            None
        };
        Ok((environment, surface))
    }
}
