//! Compile a scene organization into DXR geometry descriptors and compact
//! instance records. Source vertex/index buffers remain shared with raster.
use super::{Bottom, Build, Geometry, Inputs, Result, blas, buffer, partition::address};
use crate::native::runtime::ray::organization::{Layout, REMAPPED};
use glam::Mat4;
use rustc_hash::FxHashMap;
use std::rc::Rc;
use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32B32_FLOAT},
};

#[derive(PartialEq, Eq, Hash)]
struct Key {
    vertex: u64,
    index: u64,
    vertices: u32,
    indices: u32,
    stride: u32,
    relative: [u32; 12],
    opaque: bool,
}

pub(super) struct Job {
    pub level: Rc<Bottom>,
    pub descriptors: Vec<Geometry>,
}

impl Job {
    pub fn inputs(&self) -> Inputs {
        let mut input = blas(&self.descriptors[0], false);
        input.NumDescs = self.descriptors.len() as u32;
        input
    }
}

pub(super) struct Organized {
    pub layout: Rc<Layout>,
    pub records: Vec<[u32; 16]>,
    pub jobs: Vec<Job>,
    pub owned: Rc<[Option<Rc<Bottom>>]>,
    levels: Rc<FxHashMap<Vec<Key>, Rc<Bottom>>>,
    // Geometry transforms are read by the native build, never by a shader.
    _transforms: Option<ID3D12Resource>,
}

impl Organized {
    pub fn new(
        device: &ID3D12Device,
        data: &Build,
        previous: Option<&Self>,
        prebuild: impl Fn(&Inputs) -> [u64; 2],
        allocate: impl Fn(u64, D3D12_RESOURCE_STATES) -> Result<ID3D12Resource>,
    ) -> Result<Option<Self>> {
        let Some(layout) = &data.organization else {
            return Ok(None);
        };
        if let Some(old) = previous.filter(|old| Rc::ptr_eq(&old.layout.groups, &layout.groups)) {
            // Only standalone transforms or poses changed. The immutable
            // group addresses and their leading TLAS records are still valid.
            let mut records = Vec::with_capacity(layout.count());
            records.extend_from_slice(&old.records[..layout.groups.len()]);
            return Ok(Some(Self {
                layout: Rc::clone(layout),
                records,
                jobs: Vec::new(),
                owned: Rc::clone(&old.owned),
                levels: Rc::clone(&old.levels),
                _transforms: None,
            }));
        }
        let mut jobs = Vec::new();
        let mut levels = FxHashMap::default();
        let mut records = Vec::with_capacity(layout.count());
        let mut owned = vec![None; data.meshes.len()].into_boxed_slice();
        let mut ids = 2 + 10 * data.count as u32;
        // DXR requires a 16-byte alignment. A row-major 3x4 matrix is 48 bytes.
        let mut transforms = Vec::<[u32; 12]>::new();
        for group in layout.groups.iter() {
            let model = group.model();
            let keys: Vec<_> = group
                .parts
                .iter()
                .map(|p| {
                    let mesh = &data.meshes[p.mesh];
                    let (vertex, index) = mesh.geometry.addresses(None, address);
                    // A mixed group's model is a translation. Subtraction avoids
                    // an inverse/matrix multiply and preserves its linear part.
                    let relative = if model == p.model {
                        Mat4::IDENTITY
                    } else {
                        let mut relative = p.model;
                        relative.w_axis -= model.w_axis.truncate().extend(0.);
                        relative
                    };
                    Key {
                        vertex,
                        index: index + 12 * u64::from(p.triangles.start),
                        vertices: mesh.vertices,
                        indices: 3 * p.triangles.len() as u32,
                        stride: mesh.stride,
                        relative: rows(relative),
                        opaque: data.instances[p.slot].opacity_corners.is_none(),
                    }
                })
                .collect();
            let level = if let Some(level) = levels
                .get(&keys)
                .or_else(|| previous.and_then(|old| old.levels.get(&keys)))
            {
                Rc::clone(level)
            } else {
                let descriptors: Vec<_> = keys
                    .iter()
                    .map(|k| {
                        let offset = if k.relative == rows(Mat4::IDENTITY) {
                            0
                        } else {
                            transforms.push(k.relative);
                            transforms.len() as u64 * 48
                        };
                        Geometry {
                            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                            Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NO_DUPLICATE_ANYHIT_INVOCATION
                                | if k.opaque {
                                    D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE
                                } else {
                                    D3D12_RAYTRACING_GEOMETRY_FLAG_NONE
                                },
                            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                                Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                                    Transform3x4: offset,
                                    VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                                    VertexCount: k.vertices,
                                    IndexCount: k.indices,
                                    IndexFormat: DXGI_FORMAT_R32_UINT,
                                    IndexBuffer: k.index,
                                    VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                                        StartAddress: k.vertex,
                                        StrideInBytes: u64::from(k.stride),
                                    },
                                },
                            },
                        }
                    })
                    .collect();
                let mut input = blas(&descriptors[0], false);
                input.NumDescs = descriptors.len() as u32;
                // Prebuild sizes depend on the transform's presence. The
                // address is finalized before the build is ever recorded.
                let [size, scratch] = prebuild(&input);
                let level = Bottom::new(
                    allocate(size, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)?,
                    size,
                    scratch,
                );
                jobs.push(Job {
                    level: Rc::clone(&level),
                    descriptors,
                });
                level
            };
            for part in &group.parts {
                owned[part.mesh] = Some(Rc::clone(&level));
            }
            records.push(record(
                model,
                REMAPPED | ids | (u32::from(group.mask) << 24),
                0,
                address(&level.handle),
            ));
            ids += group.parts.len() as u32;
            levels.insert(keys, level);
        }
        let transforms = (!transforms.is_empty())
            .then(|| {
                let bytes = bytemuck::cast_slice(&transforms);
                buffer::create(
                    device,
                    bytes.len(),
                    D3D12_HEAP_TYPE_UPLOAD,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    D3D12_RESOURCE_FLAG_NONE,
                    Some(bytes),
                )
            })
            .transpose()?;
        if let Some(t) = &transforms {
            let base = address(t);
            for desc in jobs.iter_mut().flat_map(|j| &mut j.descriptors) {
                // SAFETY: every descriptor in the organized layout is triangles.
                let triangle = unsafe { &mut desc.Anonymous.Triangles };
                if triangle.Transform3x4 != 0 {
                    triangle.Transform3x4 += base - 48;
                }
            }
        }
        Ok(Some(Self {
            layout: Rc::clone(layout),
            records,
            jobs,
            owned: owned.into(),
            levels: Rc::new(levels),
            _transforms: transforms,
        }))
    }

    pub fn append_standalone(&mut self, layout: &Layout, metadata: &[[u32; 4]]) {
        for [slot_mask, alpha, low, high] in metadata.iter().copied() {
            let slot = (slot_mask & 0x00ff_ffff) as usize;
            if slot_mask >> 24 != 0 && !layout.owned[slot] {
                let flags = u32::from(alpha >> 30 == 2) << 27;
                let corners = alpha & 0x00ff_ffff;
                let va = u64::from(low) | (u64::from(high) << 32);
                self.records
                    .push(record(layout.models[slot], slot_mask, flags | corners, va));
            }
        }
        debug_assert_eq!(self.records.len(), layout.count());
    }

    pub fn bottom_bytes(&self) -> u64 {
        let mut seen = rustc_hash::FxHashSet::default();
        self.levels
            .values()
            .filter(|b| seen.insert(Rc::as_ptr(b)))
            .map(|b| b.bytes)
            .sum()
    }
}

fn rows(model: Mat4) -> [u32; 12] {
    let mut rows = [0; 12];
    for (dst, v) in rows.iter_mut().zip(model.transpose().to_cols_array()) {
        *dst = v.to_bits();
    }
    rows
}

fn record(model: Mat4, slot_mask: u32, hit_group: u32, va: u64) -> [u32; 16] {
    let mut result = [0; 16];
    result[..12].copy_from_slice(&rows(model));
    result[12..].copy_from_slice(&[slot_mask, hit_group, va as u32, (va >> 32) as u32]);
    result
}
