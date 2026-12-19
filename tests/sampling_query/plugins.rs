use super::*;
use std::{cell::Cell, rc::Rc};
use tileink::scene3d::{
    Msaa, Renderer3D, View,
    pbr::{self, plugins::*},
};
use tileink::{
    NativeError, NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch,
    ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderSources, ShaderTextureFormat as F,
};

struct Effect(&'static str, Rc<Cell<i32>>);
struct Active(ShaderPipeline, Rc<Cell<i32>>);
impl RayPlugin for Effect {
    fn name(&self) -> &'static str {
        self.0
    }
    fn stage(&self) -> RayStage {
        RayStage::LinearEffect
    }
    fn create(
        &self,
        _: &NativeContext,
        [w, h]: [u32; 2],
    ) -> std::result::Result<Box<dyn RayPass>, NativeError> {
        let source = "
Texture2D<float4> color:register(t0);
RWTexture2D<float4> result:register(u1);
[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID){
    uint w,h;color.GetDimensions(w,h);
    if(p.x<w && p.y<h)result[p]=color[p]*float4(0.5,1,1,1);
}";
        let kernel = ShaderKernel::new(
            ShaderSources {
                hlsl: Some(source.into()),
                metal: None,
            },
            "main",
            [8, 8, 1],
            vec![
                ShaderBinding {
                    slot: 0,
                    name: "color".into(),
                    kind: B::Texture,
                },
                ShaderBinding {
                    slot: 1,
                    name: "result".into(),
                    kind: B::WriteTexture(F::Rgba32Float),
                },
            ],
        )
        .map_err(|e| NativeError::Recording(e.into()))?;
        let pipeline = ShaderPipeline::new(
            (0..2)
                .map(|index| ShaderResource::External {
                    index,
                    kind: R::Texture(F::Rgba32Float),
                })
                .collect(),
            vec![ShaderPass {
                kernel,
                bindings: vec![(0, 0), (1, 1)],
                dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
            }],
        )
        .map_err(|e| NativeError::Recording(e.into()))?;
        Ok(Box::new(Active(pipeline, Rc::clone(&self.1))))
    }
}
impl RayPass for Active {
    fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        frame: RayFrame<'_>,
    ) -> std::result::Result<(), NativeError> {
        if self.1.get() < 0 {
            return Ok(());
        }
        let input = b.import_texture(frame.color)?;
        b.record(&self.0, &[input, frame.output])
    }
    fn accepted(&mut self) {
        self.1.set(self.1.get() + 1);
    }
    fn reset(&mut self) {
        self.1.set(0);
    }
}

#[test]
fn ordered_hdr_plugins_and_disabled_path_have_distinct_gpu_work() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
            geometry: &chain,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(17, 13)?;
    let mut renderer = Renderer3D::new(&ctx);
    let draw = |r: &mut Renderer3D| {
        scene.render_rays(
            r,
            &target,
            [17, 13],
            View::default(),
            pbr::RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting: pbr::DirectLighting::Deferred,
                bounces: 0,
                environment: [0.; 3],
                ..Default::default()
            },
            &[Light::lux([0., 0., -1.], [3.; 3])],
        )
    };
    let base = draw(&mut renderer)?;
    let n = base.submissions.len();
    let bytes = base.stats.surface_bytes;
    base.wait()?;
    let bare = d.read_f32(renderer.ray_output().unwrap())?;
    assert!(bare[110][0] > 0.);
    let a = Rc::new(Cell::new(0));
    let b = Rc::new(Cell::new(0));
    let make = |name, c: &Rc<Cell<i32>>| Box::new(Effect(name, Rc::clone(c))) as Box<dyn RayPlugin>;
    assert!(
        renderer
            .set_ray_plugins(vec![make("a", &a), make("a", &b)])
            .is_err()
    );
    assert!(renderer.ray_output().is_some());
    renderer.set_ray_plugins(vec![make("a", &a), make("b", &b)])?;
    assert!(renderer.ray_output().is_none());
    let active = draw(&mut renderer)?;
    assert_eq!(active.submissions.len(), n + 2);
    assert_eq!(active.stats.surface_bytes, bytes + 32 * 17 * 13);
    active.wait()?;
    let filtered = d.read_f32(renderer.ray_output().unwrap())?;
    assert_eq!(renderer.ray_plan().unwrap().passes, 2);
    assert_eq!(bare[110][0] * 0.25, filtered[110][0]);
    assert_eq!(bare[110][1..], filtered[110][1..]);
    assert_eq!((a.get(), b.get()), (1, 1));
    b.set(-1);
    assert!(draw(&mut renderer).is_err());
    assert_eq!((a.get(), b.get()), (0, 0));
    assert!(renderer.ray_output().is_none());
    let in_flight = draw(&mut renderer)?;
    renderer.set_ray_plugins(vec![])?;
    in_flight.wait()?;
    let restored = draw(&mut renderer)?;
    assert_eq!(
        (restored.submissions.len(), restored.stats.surface_bytes),
        (n, bytes)
    );
    restored.wait()?;
    assert_eq!(renderer.ray_plan().unwrap().passes, 0);
    assert_eq!(d.read_f32(renderer.ray_output().unwrap())?, bare);
    Ok(())
}
