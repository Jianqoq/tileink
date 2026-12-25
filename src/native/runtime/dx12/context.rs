//! Device selection, creation and immutable rendering limits.
use super::*;
use crate::native::runtime::renderer::recording::Limits;

impl Dx12 {
    pub(in crate::native::runtime) fn memory_usage(&self) -> Option<crate::NativeMemory> {
        let adapter = self.gpu.memory_adapter.as_ref()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: This queue uses node zero. The retained adapter and the
        // output storage are valid for the duration of the query.
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &raw mut info) }
            .ok()?;
        Some(crate::NativeMemory {
            used_bytes: info.CurrentUsage,
            budget_bytes: info.Budget,
        })
    }

    #[cfg(test)]
    pub fn new(identity: &str) -> Result<Self> {
        // Isolated verification creates native debug devices before rendering.
        // Subsequent calls are no-ops, including when foreign devices now exist.
        // SAFETY: The test creation gate serializes debug-layer configuration before creating this device.
        unsafe {
            debug::enable_validation()?;
        }
        Self::with_options(&crate::native::NativeContextOptions {
            physical_adapter: Some(identity.to_owned()),
            validation: true,
        })
    }

    pub fn with_options(options: &crate::native::NativeContextOptions) -> Result<Self> {
        // SAFETY: Factory, adapter and device outputs are owned COM objects; descriptors and identity storage remain live during enumeration and creation.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let mut selected = None;
            for index in 0.. {
                let adapter = match factory.EnumAdapters1(index) {
                    Ok(a) => a,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(e.into()),
                };
                let desc = adapter.GetDesc1()?;
                let bytes = [
                    desc.AdapterLuid.LowPart.to_le_bytes(),
                    desc.AdapterLuid.HighPart.to_le_bytes(),
                ]
                .concat();
                let actual = crate::hex::encode(&bytes);
                if options
                    .physical_adapter
                    .as_ref()
                    .is_none_or(|identity| identity == &actual)
                    && (options.physical_adapter.is_some()
                        || desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
                {
                    selected = Some((adapter, actual));
                    break;
                }
            }
            let (adapter, identity) =
                selected.ok_or("requested native DX12 physical GPU unavailable")?;
            let device = debug::create_device(&adapter)?;
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })?;
            Self::from_parts(&adapter, &identity, device, queue, options.validation)
        }
    }

    pub fn from_imported(
        descriptor: crate::native::interop::dx12::ContextDescriptor,
    ) -> Result<Self> {
        // SAFETY: The caller retains the imported device and queue; their identity and queue type are checked before use.
        unsafe {
            let crate::native::interop::dx12::ContextDescriptor {
                device,
                queue,
                validation,
            } = descriptor;
            if queue.GetDesc().Type != D3D12_COMMAND_LIST_TYPE_DIRECT {
                return Err("Tileink requires a DIRECT DX12 queue".into());
            }
            let mut queue_device = None;
            queue.GetDevice(&raw mut queue_device)?;
            let queue_device: ID3D12Device = queue_device.ok_or("DX12 queue has no device")?;
            if queue_device.cast::<windows::core::IUnknown>()?.as_raw()
                != device.cast::<windows::core::IUnknown>()?.as_raw()
            {
                return Err("DX12 queue belongs to another device".into());
            }
            let luid = device.GetAdapterLuid();
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(luid)?;
            let identity = crate::hex::encode(
                &[luid.LowPart.to_le_bytes(), luid.HighPart.to_le_bytes()].concat(),
            );
            Self::from_parts(&adapter, &identity, device, queue, validation)
        }
    }

    fn from_parts(
        adapter: &IDXGIAdapter1,
        identity: &str,
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        validation: bool,
    ) -> Result<Self> {
        // SAFETY: The supplied device, queue and adapter are live same-device COM objects; all output storage is initialized and retained by the context.
        unsafe {
            let messages = Validation::new(if validation {
                Some(device.cast().map_err(|error| format!(
                    "DX12 validation requires a debug layer enabled before device creation: {error}"
                ))?)
            } else {
                None
            });
            // A DXIL blob compiled by the same driver under two D3D12 runtimes
            // can still produce incompatible cached pipeline states.
            let sdk = device
                .cast::<ID3D12DeviceConfiguration>()
                .map_or(0, |c| c.GetDesc().SDKVersion);
            let cache_identity = compute_pipeline::identity(adapter, identity, sdk)?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = CreateEventW(None, false, false, None)?;
            Ok(Self {
                gpu: GpuOwners {
                    sdk,
                    ray_tier: features::ray_tier(&device),
                    reorders_threads: features::reorders_threads(&device),
                    memory_adapter: adapter.cast().ok(),
                    frequency: queue.GetTimestampFrequency().unwrap_or_default(),
                    timers: super::timing::Pool::default(),
                    readbacks: super::buffer_cache::Readbacks::default(),
                    textures: super::texture_cache::Pool::default(),
                    device,
                    messages,
                    queue,
                    fence,
                    pending: Pending::new(),
                    staging: super::buffer_cache::Pool::default(),
                    streams: super::staging::Streams::default(),
                    storage: super::buffer_cache::Pool::default(),
                    tables: Vec::new(),
                    commands: Vec::new(),
                    compute_commands: Vec::new(),
                    compute_queue: std::cell::OnceCell::new(),
                    compute_pipelines: BTreeMap::new(),
                    cache_identity,
                },
                event,
                warmup: super::super::warmup::Warmup::default(),
                retirement: Retirement::Idle,
                #[cfg(test)]
                inject_signal_failure: false,
            })
        }
    }

    #[allow(
        clippy::unused_self,
        reason = "The adapter API queries device limits uniformly; DX12 specifies fixed limits"
    )]
    pub const fn limits(&self) -> Limits {
        Limits {
            image_dimension: D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION,
            atlas_pages: D3D12_REQ_TEXTURE2D_ARRAY_AXIS_DIMENSION,
            texture_table_len: crate::shared::gpu_constants::NATIVE_TEXTURE_TABLE_CAPACITY,
            storage_buffer_bytes: u32::MAX,
            dispatch_dimension: D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION,
        }
    }
}

impl Dx12 {
    pub(in crate::native::runtime) fn start_warmup(
        &mut self,
        mut plan: super::super::warmup::Manifest,
    ) -> Result<usize> {
        plan.check_ray_generation(
            self.ray_queries(),
            self.opacity_micromaps(),
            self.reorders_threads(),
        )?;
        let device = self.gpu.device.clone();
        let identity = self.gpu.cache_identity.clone();
        let messages = self.gpu.messages.clone();
        plan.serial = messages.queue.is_some();
        let jobs = self
            .warmup
            .start(plan, &self.gpu.compute_pipelines, move |batch, out| {
                compute_pipeline::prepare(&device, &identity, &messages, out, batch)
            })?;
        // No interleaving of debug-layer message ranges with rendering.
        if self.gpu.messages.queue.is_some() {
            self.finish_warmup()?;
        }
        Ok(jobs)
    }
    pub(in crate::native::runtime) fn finish_warmup(&mut self) -> Result<usize> {
        self.warmup.finish(&mut self.gpu.compute_pipelines)
    }
}
