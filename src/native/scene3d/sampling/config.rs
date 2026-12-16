/// A sample dimension identifies a draw, not the number of calls so far.
/// Pick a different dimension for each independent candidate within a domain.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[repr(u32)]
pub enum Domain {
    Camera,
    Lens,
    Time,
    LightChoice,
    LightSurface,
    ScatterChoice,
    ScatterDirection,
    Termination,
    Reservoir,
    Spatial,
    Temporal,
    User,
}

impl Domain {
    pub const COUNT: usize = Self::User as usize + 1;
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Address {
    pub pixel: [u32; 2],
    pub domain: Domain,
    pub bounce: u32,
    pub dimension: u32,
}

impl Address {
    #[must_use]
    pub const fn new(pixel: [u32; 2], domain: Domain) -> Self {
        Self {
            pixel,
            domain,
            bounce: 0,
            dimension: 0,
        }
    }

    #[must_use]
    pub const fn at(self, bounce: u32, dimension: u32) -> Self {
        Self {
            bounce,
            dimension,
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum Sequence {
    Pcg,
    #[default]
    OwenSobol,
    Stbn,
    ZPlusPlus,
}

impl Sequence {
    pub const ALL: [Self; 4] = [Self::Pcg, Self::OwenSobol, Self::Stbn, Self::ZPlusPlus];
}

/// One sequence per semantic domain. No shader variants for combinations.
#[derive(Debug, Clone, Copy)]
pub struct Sequences(u32);
impl Sequences {
    #[must_use]
    pub const fn uniform(sequence: Sequence) -> Self {
        Self(sequence as u32 * 0x5555_5555)
    }
    #[must_use]
    pub const fn with(mut self, domain: Domain, sequence: Sequence) -> Self {
        let shift = domain as u32 * 2;
        self.0 = (self.0 & !(3 << shift)) | ((sequence as u32) << shift);
        self
    }
    #[must_use]
    pub const fn get(self, domain: Domain) -> Sequence {
        Sequence::ALL[((self.0 >> (domain as u32 * 2)) & 3) as usize]
    }
    /// Two bits per domain. Pass this word as a uniform to `ti_address`.
    #[must_use]
    pub const fn packed(self) -> u32 {
        self.0 & ((1 << (2 * Domain::COUNT)) - 1)
    }
    #[must_use]
    pub fn uses(self, seq: Sequence) -> bool {
        (0..Domain::COUNT).any(|i| (self.0 >> (i * 2)) & 3 == seq as u32)
    }
}
impl Default for Sequences {
    fn default() -> Self {
        Self::uniform(Sequence::default())
    }
}

pub const MAX_SPP: u32 = 65536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplingError(pub(crate) &'static str);

impl std::fmt::Display for SamplingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for SamplingError {}

/// Low bits enumerate samples inside a frame. At the end of the 32-bit
/// sequence, begin a fresh scramble rather than replaying frame zero.
#[derive(Clone, Copy, Debug)]
pub struct Sampler {
    pub(super) seed: u32,
    pub(super) sequences: Sequences,
    pub(super) capacity: u32,
    pub(super) bits: u32,
    pub(super) frame: u32,
}

impl Sampler {
    /// # Errors
    /// The capacity must be in `1..=MAX_SPP`.
    pub fn new(seed: u32, sequences: Sequences, capacity: u32) -> Result<Self, SamplingError> {
        if !(1..=MAX_SPP).contains(&capacity) {
            return Err(SamplingError("invalid samples per frame"));
        }
        Ok(Self {
            seed,
            sequences,
            capacity,
            bits: capacity.next_power_of_two().ilog2(),
            frame: 0,
        })
    }
    #[must_use]
    pub const fn frame(self, frame: u32) -> Self {
        Self { frame, ..self }
    }
    #[must_use]
    pub const fn capacity(self) -> u32 {
        self.capacity
    }
    #[must_use]
    pub const fn sequence(self, domain: Domain) -> Sequence {
        self.sequences.get(domain)
    }
    #[must_use]
    pub const fn index(self, sample: u32) -> Option<u64> {
        if sample >= self.capacity {
            return None;
        }
        Some(((self.frame as u64) << self.bits) | sample as u64)
    }
}
