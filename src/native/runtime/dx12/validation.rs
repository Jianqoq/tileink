use super::Result;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::{
            D3D12_ERROR_ADAPTER_NOT_FOUND, D3D12_ERROR_DRIVER_VERSION_MISMATCH, E_INVALIDARG,
        },
        Graphics::Direct3D12::*,
    },
    core::HRESULT,
};

#[derive(Clone)]
pub struct Validation {
    pub queue: Option<ID3D12InfoQueue>,
    rejected_cache_messages: Arc<Mutex<BTreeSet<u64>>>,
}

impl Validation {
    pub fn new(queue: Option<ID3D12InfoQueue>) -> Self {
        Self {
            queue,
            rejected_cache_messages: Arc::default(),
        }
    }

    pub fn count(&self) -> u64 {
        // SAFETY: The retained info queue is live and this call only queries its message count.
        unsafe {
            self.queue
                .as_ref()
                .map_or(0, |queue| queue.GetNumStoredMessages())
        }
    }
    pub fn record_cache_rejection(&self, start: u64) -> Result<()> {
        let Some(queue) = &self.queue else {
            return Ok(());
        };
        // SAFETY: The retained queue is live; message reads use the queue-reported buffer size.
        unsafe {
            for index in start..queue.GetNumStoredMessages() {
                let (id, _, description) = message(queue, index)?;
                if cache_message(id) {
                    // Keep the original queue intact and exempt only known cache
                    // diagnostics from this failed creation attempt. All unrelated
                    // errors, including earlier errors, still fail validation.
                    self.rejected_cache_messages
                        .lock()
                        .map_err(|_| "validation log poisoned")?
                        .insert(index);
                    eprintln!("native DX12 rejected pipeline cache: {description}");
                }
            }
        }
        Ok(())
    }
}

pub const fn cache_retryable(code: HRESULT) -> bool {
    matches!(
        code,
        E_INVALIDARG | D3D12_ERROR_ADAPTER_NOT_FOUND | D3D12_ERROR_DRIVER_VERSION_MISMATCH
    )
}

const fn cache_message(id: D3D12_MESSAGE_ID) -> bool {
    matches!(
        id,
        D3D12_MESSAGE_ID_CREATEPIPELINESTATE_INVALIDCACHEDBLOB
            | D3D12_MESSAGE_ID_CREATEPIPELINESTATE_CACHEDBLOBADAPTERMISMATCH
            | D3D12_MESSAGE_ID_CREATEPIPELINESTATE_CACHEDBLOBDRIVERVERSIONMISMATCH
            | D3D12_MESSAGE_ID_CREATEPIPELINESTATE_CACHEDBLOBDESCMISMATCH
    )
}

fn message(
    queue: &ID3D12InfoQueue,
    index: u64,
) -> Result<(D3D12_MESSAGE_ID, D3D12_MESSAGE_SEVERITY, String)> {
    // SAFETY: The first query determines storage size; u64 storage provides D3D12_MESSAGE alignment and owns the returned description until copied.
    unsafe {
        let mut size = 0;
        queue.GetMessage(index, None, &raw mut size)?;
        let mut storage = vec![0u64; size.div_ceil(8)];
        let pointer = storage.as_mut_ptr().cast::<D3D12_MESSAGE>();
        queue.GetMessage(index, Some(pointer), &raw mut size)?;
        let message = &*pointer;
        let description = std::slice::from_raw_parts(
            message.pDescription.cast::<u8>(),
            message.DescriptionByteLength,
        );
        Ok((
            message.ID,
            message.Severity,
            String::from_utf8_lossy(description).into_owned(),
        ))
    }
}

pub fn assert_valid(validation: &Validation) -> Result<()> {
    let Some(queue) = &validation.queue else {
        return Ok(());
    };
    // SAFETY: The retained queue is live and message copies use the bounded query helper.
    unsafe {
        // One SDK warning should not conceal a later synchronization error.
        let mut messages = BTreeSet::new();
        for index in 0..queue.GetNumStoredMessages() {
            let (id, severity, description) = message(queue, index)?;
            if severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0
                && !validation
                    .rejected_cache_messages
                    .lock()
                    .map_err(|_| "validation log poisoned")?
                    .contains(&index)
            {
                messages.insert(format!(
                    "{} {}",
                    id.0,
                    description.trim_end_matches(char::from(0))
                ));
            }
        }
        if !messages.is_empty() {
            return Err(format!("DX12 validation: {messages:?}").into());
        }
    }
    Ok(())
}

#[test]
fn cache_recovery_never_masks_device_loss_or_unrelated_validation() {
    assert!(cache_retryable(E_INVALIDARG));
    assert!(cache_retryable(D3D12_ERROR_DRIVER_VERSION_MISMATCH));
    assert!(!cache_retryable(
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED
    ));
    assert!(!cache_retryable(windows::Win32::Foundation::E_OUTOFMEMORY));
    assert!(cache_message(
        D3D12_MESSAGE_ID_CREATEPIPELINESTATE_CACHEDBLOBDESCMISMATCH
    ));
    assert!(!cache_message(D3D12_MESSAGE_ID_UNKNOWN));
}
