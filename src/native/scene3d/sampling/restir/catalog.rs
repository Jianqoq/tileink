//! For large domains, cache only paths actually requested by resampling.
//! A miss is cached too. The inverse MIS evaluation may query the previous
//! frame at a key which did not exist in that pixel's initial reservoir.
use super::super::reuse::Surface;
use super::{Evaluation, Path, Pixel, Result, Settings};
use std::cell::RefCell;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Request {
    pub frame: u32,
    pub pixel: [u32; 2],
    pub key: u32,
}

type Sparse = RefCell<Vec<(u32, Option<Evaluation>)>>;
enum Catalog {
    Dense(Vec<Option<Evaluation>>),
    Sparse {
        frame: u32,
        pixel: [u32; 2],
        area: f32,
        entries: Sparse,
    },
}
pub(super) struct Local {
    pub surface: Surface,
    catalog: Catalog,
}

pub(super) struct Lookup<F> {
    pub settings: Settings,
    pub evaluate: F,
}
impl Local {
    pub fn new(p: &Pixel, s: Settings, frame: u32, pixel: [u32; 2]) -> Self {
        let catalog = if p.paths.is_empty() {
            Catalog::Sparse {
                frame,
                pixel,
                area: p.primary_footprint,
                entries: RefCell::default(),
            }
        } else {
            Catalog::Dense(
                p.paths
                    .iter()
                    .map(|v| v.as_ref().map(|path| path.map(s, p.primary_footprint)))
                    .collect(),
            )
        };
        Self {
            surface: p.surface,
            catalog,
        }
    }

    pub fn at(
        &self,
        key: u32,
        lookup: &mut Lookup<impl FnMut(Request) -> Option<Path>>,
    ) -> Result<Option<Evaluation>> {
        match &self.catalog {
            Catalog::Dense(entries) => Ok(entries[key as usize]),
            Catalog::Sparse {
                frame,
                pixel,
                area,
                entries,
            } => {
                if let Some((_, v)) = entries.borrow().iter().find(|(k, _)| *k == key) {
                    return Ok(*v);
                }
                let request = Request {
                    frame: *frame,
                    pixel: *pixel,
                    key,
                };
                let evaluation = (lookup.evaluate)(request)
                    .map(|v| v.evaluate(lookup.settings, *area))
                    .transpose()?;
                entries.borrow_mut().push((key, evaluation));
                Ok(evaluation)
            }
        }
    }
}
