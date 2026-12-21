//! Independent record and scratch buffers for the selected top-level layout.
use super::*;
use crate::native::runtime::ray::TopPlan;

pub(super) struct Workspace {
    pub records: Rc<Arena>,
    memory: Rc<Arena>,
    pub scratch: u64,
    pub alignment: u64,
}
impl Workspace {
    pub fn new(
        v: &Vulkan,
        plan: &TopPlan,
        old: Option<&Self>,
        alignment: u64,
        address: impl Fn(&Arena) -> u64,
    ) -> Result<(Self, bool)> {
        let allocate = |bytes, usage| {
            Arena::new(
                &v.device,
                &v.memory,
                &[bytes],
                usage | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER,
                M::DEVICE_LOCAL,
            )
            .map(Rc::new)
        };
        let bytes = plan.records;
        let records = match old.filter(|s| s.records.capacities[0] >= bytes) {
            Some(s) => Rc::clone(&s.records),
            None => allocate(
                bytes,
                U::TRANSFER_DST
                    | U::INDIRECT_BUFFER
                    | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
            )?,
        };
        let required = plan.scratch + alignment;
        let existing = old.filter(|s| s.memory.capacities[0] >= required);
        let memory = match existing {
            Some(s) => Rc::clone(&s.memory),
            None => allocate(required, U::empty())?,
        };
        let reused = existing.is_some();
        let scratch = align(address(&memory), alignment)?;
        Ok((
            Self {
                records,
                memory,
                scratch,
                alignment,
            },
            reused,
        ))
    }
    pub fn sizes(&self) -> [u64; 2] {
        [self.records.capacities[0], self.memory.capacities[0]]
    }
}
