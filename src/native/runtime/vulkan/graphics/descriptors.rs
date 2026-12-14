//! One surface has one immutable layout. Whole pages stay with the submitting
//! frame until its fence succeeds. Every used binding is rewritten on checkout.
use super::{Result, Surface, vk};
use std::cell::RefCell;

const MAX_IDLE_SETS: usize = 1024;
const MAX_IDLE_PAGES: usize = 8;

#[derive(Default)]
pub(super) struct Cache(RefCell<Vec<Page>>);

pub(super) struct Page {
    device: ash::Device,
    pool: vk::DescriptorPool,
    sets: Vec<vk::DescriptorSet>,
}

impl Cache {
    pub(super) fn acquire(
        &self,
        surface: &Surface,
        count: usize,
        slots: u32,
    ) -> Result<Option<Page>> {
        if count == 0 {
            return Ok(None);
        }
        let mut idle = self.0.borrow_mut();
        if let Some((i, _)) = idle
            .iter()
            .enumerate()
            .filter(|(_, p)| p.sets.len() >= count)
            .min_by_key(|(_, p)| p.sets.len())
        {
            return Ok(Some(idle.swap_remove(i)));
        }
        let capacity = if count <= MAX_IDLE_SETS {
            count.next_power_of_two()
        } else {
            count
        };
        let n = u32::try_from(capacity)?;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: n
                    .checked_mul(slots)
                    .ok_or("graphics descriptor count overflow")?,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::UNIFORM_BUFFER,
                descriptor_count: n,
            },
        ];
        let device = &surface.device;
        // SAFETY: One uniform and 'slots' images per set match this surface.
        // Install the owner before the second fallible allocation.
        unsafe {
            let mut page = Page {
                device: device.clone(),
                pool: device.create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(n)
                        .pool_sizes(&sizes),
                    None,
                )?,
                sets: Vec::new(),
            };
            page.sets = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(page.pool)
                    .set_layouts(&vec![surface.state.descriptors; capacity]),
            )?;
            Ok(Some(page))
        }
    }

    pub(super) fn retire(&self, page: Page) {
        let mut idle = self.0.borrow_mut();
        if page.sets.len() > MAX_IDLE_SETS {
            return;
        }
        // Prefer pages that also fit smaller passes after a growth burst.
        while idle.len() >= MAX_IDLE_PAGES
            || idle.iter().map(|p| p.sets.len()).sum::<usize>() + page.sets.len() > MAX_IDLE_SETS
        {
            let Some((i, smallest)) = idle.iter().enumerate().min_by_key(|(_, p)| p.sets.len())
            else {
                break;
            };
            if smallest.sets.len() >= page.sets.len() {
                return;
            }
            idle.swap_remove(i);
        }
        idle.push(page);
    }
}

impl Page {
    pub(super) fn sets(&self) -> &[vk::DescriptorSet] {
        &self.sets
    }

    #[cfg(test)]
    pub(super) const fn pool(&self) -> vk::DescriptorPool {
        self.pool
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: No command still using this page can be pending.
        unsafe { self.device.destroy_descriptor_pool(self.pool, None) }
    }
}
