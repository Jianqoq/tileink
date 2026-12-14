use super::*;

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn completed_descriptor_heaps_are_reused_without_in_flight_aliasing() -> Result<()> {
    if super::super::isolation::run(
        "native::runtime::dx12::command_cache_tests::completed_descriptor_heaps_are_reused_without_in_flight_aliasing",
    )? {
        return Ok(());
    }
    let mut device = Dx12::with_options(&crate::NativeContextOptions {
        physical_adapter: Some(std::env::var("TILEINK_NATIVE_GPU")?),
        validation: false,
    })?;
    let batch = |passes, color| -> Result<_> {
        use crate::native::runtime::program::filter::{self, BasicFilter};
        use crate::shared::filter_config::FilterConfig;
        let mut batch = super::super::compute::ComputeBatch::new();
        let image = batch.texture_rgba8([8, 8], vec![0; 256])?;
        for _ in 0..passes {
            filter::encode(
                &mut batch,
                BasicFilter::Clear,
                FilterConfig {
                    width: 8,
                    height: 8,
                    region_width: 8,
                    region_height: 8,
                    clear_color: color,
                    ..Default::default()
                },
                None,
                None,
                image,
            )?;
        }
        batch.readback(image)?;
        Ok(batch)
    };
    let heaps = |device: &Dx12, ticket: &super::super::submissions::Ticket| {
        let frame = device.gpu.pending.get(ticket).unwrap();
        frame.descriptor_heaps()
    };
    let first = device.submit_compute(&batch(4, 0xff11_2233)?)?;
    let empty = device.submit_compute(&super::super::compute::ComputeBatch::new())?;
    let second = device.submit_compute(&batch(4, 0xff44_5566)?)?;
    let a = heaps(&device, &first);
    let b = heaps(&device, &second);
    let frame = device.gpu.pending.get(&first).unwrap();
    let first_list = frame.list.clone();
    let frame = device.gpu.pending.get(&empty).unwrap();
    let empty_list = frame.list.clone();
    assert_ne!(
        a[0].as_raw(),
        b[0].as_raw(),
        "in-flight heaps must remain exclusive"
    );
    assert_eq!(
        device.readback_batch(&first)?[0],
        0xff11_2233_u32.to_le_bytes().repeat(64)
    );
    assert!(device.readback_batch(&empty)?.is_empty());
    // A graphics-only or copy-only submission can retire between two compute
    // passes. It must leave the previous dispatch's idle heap available.
    let idle = device.gpu.tables.len();
    assert_ne!(idle, 0);
    let copy = device.submit_compute(&batch(0, 0)?)?;
    assert_eq!(device.readback_batch(&copy)?[0], vec![0; 256]);
    assert_eq!(device.gpu.tables.len(), idle);
    let third = device.submit_compute(&batch(2, 0xff77_8899)?)?;
    let frame = device.gpu.pending.get(&third).unwrap();
    assert!(
        [first_list.as_raw(), empty_list.as_raw()].contains(&frame.list.as_raw()),
        "completed command list should be reused"
    );
    assert_eq!(
        heaps(&device, &third)[0].as_raw(),
        a[0].as_raw(),
        "completed heap should be reused"
    );
    assert_eq!(
        device.readback_batch(&third)?[0],
        0xff77_8899_u32.to_le_bytes().repeat(64)
    );
    assert_eq!(
        device.readback_batch(&second)?[0],
        0xff44_5566_u32.to_le_bytes().repeat(64)
    );
    let large = device.submit_compute(&batch(40, 0xffaa_bbcc)?)?;
    assert_eq!(
        device.readback_batch(&large)?[0],
        0xffaa_bbcc_u32.to_le_bytes().repeat(64)
    );
    let free = device.gpu.tables.len();
    let free_commands = device.gpu.commands.len();
    device.inject_signal_failure = true;
    assert!(device.submit_compute(&batch(2, 0xff12_3456)?).is_err());
    assert!(device.unconfirmed());
    assert_eq!(device.gpu.commands.len(), free_commands - 1);
    assert_eq!(
        device.gpu.tables.len(),
        free - 1,
        "unknown completion cannot recycle heaps"
    );
    assert!(device.submit_compute(&batch(2, 0xff12_3456)?).is_err());
    assert_eq!(device.gpu.tables.len(), free - 1);
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn readback_pool_respects_fences_and_logical_lengths() -> Result<()> {
    if super::super::isolation::run(
        "native::runtime::dx12::command_cache_tests::readback_pool_respects_fences_and_logical_lengths",
    )? {
        return Ok(());
    }
    let mut device = Dx12::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let submit = |device: &mut Dx12, bytes: Vec<u8>| -> Result<_> {
        let mut batch = super::super::compute::ComputeBatch::new();
        let input = batch.buffer(bytes)?;
        batch.readback(input)?;
        let ticket = device.submit_compute(&batch)?;
        let resource = device.gpu.pending.get(&ticket)?.readbacks[0]
            .resource
            .clone();
        Ok((ticket, resource))
    };
    let (a, first) = submit(&mut device, vec![1; 128])?;
    let (b, second) = submit(&mut device, vec![2; 128])?;
    assert_ne!(first, second);
    assert_eq!(device.readback(&b)?, vec![2; 128]);
    let (c, small) = submit(&mut device, vec![3; 4])?;
    assert_eq!(small, second);
    assert_eq!(device.readback(&c)?, vec![3; 4]);
    let (d, big) = submit(&mut device, vec![4; 256])?;
    assert_ne!(big, second);
    assert_eq!(device.readback(&d)?, vec![4; 256]);
    assert_eq!(device.readback(&a)?, vec![1; 128]);
    assert_valid(&device.validation_queue())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn transient_texture_pool_reuses_only_completed_matching_images() -> Result<()> {
    if super::super::isolation::run(
        "native::runtime::dx12::command_cache_tests::transient_texture_pool_reuses_only_completed_matching_images",
    )? {
        return Ok(());
    }
    let mut device = Dx12::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
    let submit = |device: &mut Dx12, size: [u32; 3], value: u8| -> Result<_> {
        let mut batch = super::super::compute::ComputeBatch::new();
        let image = batch.texture_array_rgba8(
            size,
            vec![value; (size.into_iter().product::<u32>() * 4) as usize],
        )?;
        batch.readback(image)?;
        let ticket = device.submit_compute(&batch)?;
        let frame = device.gpu.pending.get(&ticket)?;
        Ok((
            ticket,
            frame.textures[0].resource.clone(),
            frame.readbacks[0].resource.clone(),
        ))
    };
    let (a, first, _) = submit(&mut device, [7, 3, 2], 1)?;
    let (b, second, output) = submit(&mut device, [7, 3, 2], 2)?;
    assert_ne!(first, second);
    assert_eq!(device.readback(&b)?, vec![2; 168]);
    let (c, resized, smaller) = submit(&mut device, [7, 3, 1], 3)?;
    assert_ne!(resized, second);
    assert_eq!(smaller, output);
    assert_eq!(device.readback(&c)?, vec![3; 84]);
    let (d, swapped, _) = submit(&mut device, [3, 7, 2], 4)?;
    assert_ne!(swapped, second);
    let (e, reused, _) = submit(&mut device, [7, 3, 2], 5)?;
    assert_eq!(reused, second);
    assert_eq!(device.readback(&e)?, vec![5; 168]);
    assert_eq!(device.readback(&d)?, vec![4; 168]);
    assert_eq!(device.readback(&a)?, vec![1; 168]);
    assert_valid(&device.validation_queue())
}
