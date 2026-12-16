//! The logical shader binding ends at the last record. A device address
//! past it can supply aligned scratch without exposing it to the shader.
use super::*;
use crate::native::runtime::ray::TopPlan;

pub(super) struct Workspace {
    pub records: Rc<Arena>,
    memory: Rc<Arena>,
    record_bytes: u64,
    pub scratch: u64,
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
        let combined = old.filter(|s| Rc::ptr_eq(&s.records, &s.memory));
        let reserve = if plan.reserve != 0 {
            plan.reserve + alignment
        } else {
            0
        };
        let bytes = plan.records.max(reserve);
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
        let shared = (reserve != 0 || combined.is_some())
            && records.capacities[0] >= plan.records + required;
        let (memory, base) = if shared {
            (Rc::clone(&records), plan.records)
        } else if let Some(s) =
            old.filter(|s| !Rc::ptr_eq(&s.memory, &records) && s.memory.capacities[0] >= required)
        {
            (Rc::clone(&s.memory), 0)
        } else {
            (allocate(required, U::empty())?, 0)
        };
        let reused = old.is_some_and(|s| Rc::ptr_eq(&s.memory, &memory));
        let scratch = align(address(&memory) + base, alignment)?;
        Ok((
            Self {
                records,
                memory,
                record_bytes: plan.records,
                scratch,
            },
            reused,
        ))
    }
    pub fn sizes(&self) -> [u64; 2] {
        let total = self.memory.capacities[0];
        if Rc::ptr_eq(&self.records, &self.memory) {
            [self.record_bytes, total - self.record_bytes]
        } else {
            [self.records.capacities[0], total]
        }
    }
}
