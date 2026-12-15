//! Scene documents, reflected components and the Bevy game schedule shared by
//! Tileink Studio and the standalone host. This library has no UI dependency.
pub use bevy_tileink::{self, asset, camera, gpu, render::backdrop};
pub mod editor;
pub mod game;
pub mod input;
pub mod quality;
pub use bevy_animation;
pub use bevy_input;
mod animation;
pub mod library;
pub mod navigation;
pub use avian3d;
pub mod physics;
pub mod playback;
pub mod project;
pub mod studio;
pub mod terrain;
pub mod timeline;
pub mod views;
