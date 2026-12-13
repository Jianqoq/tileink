//! Reject invalid programs at the document boundary. History shares compiled
//! graphs and never reparses user text when a slider changes or undo runs.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;
use tileink::scene3d::pbr::graph::Graph;

pub(super) fn serialize<S: Serializer>(
    graph: &Option<Arc<Graph>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    graph.as_ref().map(|g| g.source()).serialize(s)
}
pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Arc<Graph>>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(|src| {
            src.parse::<Graph>()
                .map(Arc::new)
                .map_err(serde::de::Error::custom)
        })
        .transpose()
}
