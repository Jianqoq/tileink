use super::*;

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn storage_buffers_are_reused_after_completion_only() -> Result<()> {
    if super::super::isolation::run(
        "native::runtime::vulkan::memory_cache_tests::storage_buffers_are_reused_after_completion_only",
    )? {
        return Ok(());
    }
    let mut device = Vulkan::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let messages = device.validation_messages();
    let batch = |size, value| -> Result<_> {
        let mut batch = super::super::compute::ComputeBatch::new();
        let id = batch.buffer(vec![value; size])?;
        batch.readback(id)?;
        Ok(batch)
    };
    let buffers = |device: &Vulkan, ticket: &super::super::submissions::Ticket| {
        let frame = device.pending.get(ticket).unwrap();
        frame.storage_buffers().to_vec()
    };
    let a = device.submit_compute(&batch(4096, 17)?)?;
    let b = device.submit_compute(&batch(4096, 29)?)?;
    let first = buffers(&device, &a);
    let second = buffers(&device, &b);
    assert_ne!(first, second, "in-flight storage must not alias");
    assert_eq!(device.readback_batch(&a)?, vec![vec![17; 4096]]);
    let empty = device.submit_compute(&super::super::compute::ComputeBatch::new())?;
    assert!(device.readback_batch(&empty)?.is_empty());
    let c = device.submit_compute(&batch(2048, 53)?)?;
    assert_eq!(
        buffers(&device, &c),
        first,
        "completed storage must be reused"
    );
    assert_eq!(device.readback_batch(&c)?, vec![vec![53; 2048]]);
    assert_eq!(device.readback_batch(&b)?, vec![vec![29; 4096]]);
    let d = device.submit_compute(&batch(1024, 71)?)?;
    let e = device.submit_compute(&batch(4096, 91)?)?;
    assert_eq!(buffers(&device, &d), second);
    assert_eq!(
        buffers(&device, &e),
        first,
        "all retired slots must survive a drain"
    );
    assert_eq!(device.readback_batch(&e)?, vec![vec![91; 4096]]);
    assert_eq!(device.readback_batch(&d)?, vec![vec![71; 1024]]);
    for (size, value) in [(8192, 101), (128, 111)] {
        let ticket = device.submit_compute(&batch(size, value)?)?;
        assert_eq!(device.readback_batch(&ticket)?, vec![vec![value; size]]);
    }
    device.injected_submit_error = Some(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY);
    assert!(device.submit_compute(&batch(128, 123)?).is_err());
    assert_eq!(device.pending_count(), 0);
    let retry = device.submit_compute(&batch(128, 131)?)?;
    assert_eq!(device.readback_batch(&retry)?, vec![vec![131; 128]]);
    drop(device);
    assert!(messages.lock().unwrap().is_empty());
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn temporary_images_reuse_only_matching_retired_allocations() -> Result<()> {
    if super::super::isolation::run(
        "native::runtime::vulkan::memory_cache_tests::temporary_images_reuse_only_matching_retired_allocations",
    )? {
        return Ok(());
    }
    let mut device = Vulkan::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let messages = device.validation_messages();
    let submit = |device: &mut Vulkan, size: [u32; 2], array: bool, value: u8| -> Result<_> {
        let mut batch = super::super::compute::ComputeBatch::new();
        let bytes = vec![value; (size[0] * size[1] * 4) as usize];
        let id = if array {
            batch.texture_array_rgba8([size[0], size[1], 1], bytes)?
        } else {
            batch.texture_rgba8(size, bytes)?
        };
        batch.readback(id)?;
        let ticket = device.submit_compute(&batch)?;
        let image = device.pending.get(&ticket)?.image_identity(0);
        Ok((ticket, image))
    };
    let (a, first) = submit(&mut device, [7, 3], false, 17)?;
    let (b, second) = submit(&mut device, [7, 3], false, 28)?;
    assert!(!first.ptr_eq(&second));
    assert_eq!(device.readback(&b)?, vec![28; 84]);
    let (c, other) = submit(&mut device, [3, 7], false, 39)?;
    let (d, array) = submit(&mut device, [7, 3], true, 40)?;
    let (e, reused) = submit(&mut device, [7, 3], false, 51)?;
    assert!(!second.ptr_eq(&other));
    assert!(!second.ptr_eq(&array));
    assert!(
        second.ptr_eq(&reused),
        "the same image, memory and view should be reused"
    );
    for (ticket, value) in [(e, 51), (c, 39), (d, 40), (a, 17)] {
        assert_eq!(device.readback(&ticket)?, vec![value; 84]);
    }
    drop(device);
    assert!(second.upgrade().is_none());
    assert!(messages.lock().unwrap().is_empty());
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn readback_arena_reuses_capacity_without_exposing_old_or_in_flight_data() -> Result<()> {
    if super::super::isolation::run(
        "native::runtime::vulkan::memory_cache_tests::readback_arena_reuses_capacity_without_exposing_old_or_in_flight_data",
    )? {
        return Ok(());
    }
    let mut device = Vulkan::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let messages = device.validation_messages();
    let submit = |device: &mut Vulkan, size: usize, value: u8| -> Result<_> {
        let mut batch = super::super::compute::ComputeBatch::new();
        let a = batch.buffer(vec![value; size])?;
        let b = batch.texture_rgba8([3, 1], vec![value + 1; 12])?;
        batch.readback(a)?;
        batch.readback(b)?;
        let ticket = device.submit_compute(&batch)?;
        let handle = device
            .pending
            .get(&ticket)?
            .readback
            .as_ref()
            .unwrap()
            .buffer();
        Ok((ticket, handle))
    };
    let (a, first) = submit(&mut device, 256, 12)?;
    let (b, second) = submit(&mut device, 256, 23)?;
    assert_ne!(first, second);
    assert_eq!(device.readback_batch(&b)?, [vec![23; 256], vec![24; 12]]);
    let (c, small) = submit(&mut device, 4, 34)?;
    assert_eq!(small, second);
    assert_eq!(device.readback_batch(&c)?, [vec![34; 4], vec![35; 12]]);
    let (d, big) = submit(&mut device, 8192, 45)?;
    assert_ne!(big, small);
    assert_eq!(device.readback_batch(&d)?, [vec![45; 8192], vec![46; 12]]);
    assert_eq!(device.readback_batch(&a)?, [vec![12; 256], vec![13; 12]]);
    drop(device);
    assert!(messages.lock().unwrap().is_empty());
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn upload_dispatch_copy_and_readback_preserve_dependencies() -> Result<()> {
    use crate::native::runtime::{
        compute::{ComputeBatch, TextureCopy},
        program::filter::{self, BasicFilter},
    };
    use crate::shared::filter_config::FilterConfig;
    if super::super::isolation::run(
        "native::runtime::vulkan::memory_cache_tests::upload_dispatch_copy_and_readback_preserve_dependencies",
    )? {
        return Ok(());
    }
    let mut device = Vulkan::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let messages = device.validation_messages();
    let mut batch = ComputeBatch::new();
    let source = batch.texture_rgba8([4, 1], vec![23; 16])?;
    let destination = batch.texture_rgba8([4, 1], vec![66; 16])?;
    let clear = |batch: &mut ComputeBatch, image, x, value| {
        filter::encode(
            batch,
            BasicFilter::Clear,
            FilterConfig {
                width: 4,
                height: 1,
                region_x0: x,
                region_width: 2,
                region_height: 1,
                clear_color: u32::from_le_bytes([value; 4]),
                ..Default::default()
            },
            None,
            None,
            image,
        )
    };
    clear(&mut batch, source, 0, 37)?;
    clear(&mut batch, source, 1, 51)?;
    batch.copy_texture(TextureCopy {
        source,
        destination,
        source_origin: [1, 0, 0],
        destination_origin: [0; 3],
        extent: [3, 1, 1],
    })?;
    clear(&mut batch, destination, 0, 93)?;
    batch.readback(source)?;
    batch.readback(destination)?;
    let ticket = device.submit_compute(&batch)?;
    let pixels = |p: [u8; 4]| p.into_iter().flat_map(|v| [v; 4]).collect::<Vec<_>>();
    assert_eq!(
        device.readback_batch(&ticket)?,
        vec![pixels([37, 51, 51, 23]), pixels([93, 93, 23, 66])]
    );
    drop(device);
    assert!(messages.lock().unwrap().is_empty());
    Ok(())
}
