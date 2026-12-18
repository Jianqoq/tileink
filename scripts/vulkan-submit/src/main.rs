//! Independent Windows Vulkan submission diagnostic. No Tileink linkage or assets.
mod summary;
use ash::vk;
use std::{
    env,
    fs::File,
    io::{BufWriter, Write},
    process::ExitCode,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentThread() -> isize;
    fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
}

fn tick() -> i64 {
    let mut value = 0;
    // SAFETY: Windows writes one 64-bit value to this local.
    assert_ne!(unsafe { QueryPerformanceCounter(&mut value) }, 0);
    value
}
fn cycles() -> u64 {
    let mut value = 0;
    // SAFETY: The pseudo-handle always refers to this calling thread.
    assert_ne!(
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut value) },
        0
    );
    value
}

struct Call {
    begin: i64,
    end: i64,
    cycles: u64,
    ready: i64,
}

fn measure(adapter: &str, mode: &str, queues: usize, count: usize) -> Vec<Call> {
    let mut data = Vec::with_capacity(count);
    // SAFETY: Single-threaded ownership. The fence protects every command buffer
    // reuse and all objects are released in dependency order after the last wait.
    unsafe {
        let entry = ash::Entry::load().expect("Vulkan loader");
        let info = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let instance = entry
            .create_instance(
                &vk::InstanceCreateInfo::default().application_info(&info),
                None,
            )
            .unwrap();
        let devices = instance.enumerate_physical_devices().unwrap();
        let (gpu, props) = devices
            .iter()
            .map(|&gpu| (gpu, instance.get_physical_device_properties(gpu)))
            .find(|(_, p)| {
                p.device_name_as_c_str()
                    .unwrap()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(adapter)
            })
            .expect("no matching adapter");
        eprintln!(
            "device {:?}, Vulkan driverVersion 0x{:08x}",
            props.device_name_as_c_str().unwrap(),
            props.driver_version
        );
        let families = instance.get_physical_device_queue_family_properties(gpu);
        use vk::QueueFlags as Q;
        let family = families
            .iter()
            .position(|p| {
                let q = p.queue_flags;
                p.queue_count >= queues as u32
                    && match mode {
                        "compute" => q.contains(Q::COMPUTE) && !q.contains(Q::GRAPHICS),
                        "transfer" => {
                            q.contains(Q::TRANSFER) && !q.intersects(Q::GRAPHICS | Q::COMPUTE)
                        }
                        _ => q.contains(Q::GRAPHICS | Q::COMPUTE),
                    }
            })
            .expect("requested queue configuration unavailable") as u32;
        let priorities = [1.0, 1.0];
        let qi = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&priorities[..queues])];
        let mut features = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
        let device = instance
            .create_device(
                gpu,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&qi)
                    .push_next(&mut features),
                None,
            )
            .unwrap();
        let handles: Vec<_> = (0..queues)
            .map(|i| device.get_device_queue(family, i as u32))
            .collect();
        let pool = device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(family),
                None,
            )
            .unwrap();
        let buffers = device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .command_buffer_count(1),
            )
            .unwrap();
        let mut begin = vk::CommandBufferBeginInfo::default();
        if mode == "four" {
            begin = begin.flags(vk::CommandBufferUsageFlags::SIMULTANEOUS_USE);
        }
        device.begin_command_buffer(buffers[0], &begin).unwrap();
        device.end_command_buffer(buffers[0]).unwrap();
        let fence = device
            .create_fence(&vk::FenceCreateInfo::default(), None)
            .unwrap();
        let step = [vk::SubmitInfo::default().command_buffers(&buffers); 4];
        let empty = [vk::SubmitInfo::default()];
        let parts = match mode {
            "empty" => &empty[..],
            "zero" => &[][..],
            "four" => &step[..],
            _ => &step[..1],
        };
        let cb2 = [vk::CommandBufferSubmitInfo::default()
            .command_buffer(buffers[0])
            .device_mask(1)];
        let step2 = [vk::SubmitInfo2::default().command_buffer_infos(&cb2)];
        let submit2 = mode == "submit2";
        for n in 0..count {
            let queue = handles[n % queues];
            let start_cycles = cycles();
            let begin = tick();
            if submit2 {
                device.queue_submit2(queue, &step2, fence)
            } else {
                device.queue_submit(queue, parts, fence)
            }
            .unwrap();
            let end = tick();
            let cycles = cycles() - start_cycles;
            device.wait_for_fences(&[fence], true, u64::MAX).unwrap();
            device.reset_fences(&[fence]).unwrap();
            data.push(Call {
                begin,
                end,
                cycles,
                ready: tick(),
            });
        }
        device.destroy_fence(fence, None);
        device.destroy_command_pool(pool, None);
        device.destroy_device(None);
        instance.destroy_instance(None);
    }
    data
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" {
        eprintln!(
            "vulkan-submit OUTPUT.csv [ADAPTER=NVIDIA] [TOTAL_CALLS=65536] [base|two|compute|transfer|empty|zero|four|submit2]"
        );
        return Ok(if args.is_empty() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }
    let adapter = args.get(1).map_or("NVIDIA", String::as_str).to_lowercase();
    let count = args.get(2).map_or(Ok(65536), |s| s.parse::<usize>())?;
    let mode = args.get(3).map_or("base", String::as_str);
    if args.len() > 4
        || adapter.is_empty()
        || !matches!(
            mode,
            "base" | "two" | "compute" | "transfer" | "empty" | "zero" | "four" | "submit2"
        )
    {
        return Err("invalid arguments, see --help".into());
    }
    let queues = if mode == "two" { 2 } else { 1 };
    if count < 4 * summary::PERIOD * queues || count > 10_000_000 {
        return Err("use at least 4096 calls per queue and at most 10 million total".into());
    }
    let mut out = BufWriter::new(File::create_new(&args[0])?);
    let mut frequency = 0;
    // SAFETY: The output is a writable 64-bit local. The thread ID is diagnostic only.
    let tid = unsafe {
        assert_ne!(QueryPerformanceFrequency(&mut frequency), 0);
        GetCurrentThreadId()
    };
    let calls = measure(&adapter, mode, queues, count);
    let us = |ticks: i64| ticks as f64 * 1e6 / frequency as f64;
    writeln!(
        out,
        "n,queue,ordinal,tid,qpc_hz,begin,end,us,cycles,post_us"
    )?;
    for (i, c) in calls.iter().enumerate() {
        writeln!(
            out,
            "{},{},{},{tid},{frequency},{},{},{:.3},{},{:.3}",
            i + 1,
            i % queues,
            i / queues + 1,
            c.begin,
            c.end,
            us(c.end - c.begin),
            c.cycles,
            us(c.ready - c.end)
        )?;
    }
    out.flush()?;
    for q in 0..queues {
        let times = calls
            .iter()
            .skip(q)
            .step_by(queues)
            .map(|c| us(c.end - c.begin))
            .collect();
        let s = summary::summarize(times);
        println!(
            "{mode} queue {q} | median {:.2} us | max {:.2} us | >500 us {} | first in top phase {} | hits {}/{} | recurring at 1024 {}",
            s.median,
            s.max,
            s.slow,
            s.first.map_or_else(|| "-".into(), |n| n.to_string()),
            s.phase_hits,
            s.opportunities,
            s.recurring()
        );
    }
    Ok(ExitCode::SUCCESS)
}
