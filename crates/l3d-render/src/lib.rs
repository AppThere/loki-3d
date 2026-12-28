//! The viewport, drawn with wgpu: shading modes, overlays, gizmos and picking, into a surface the front end places.
//!
//! Not written yet: the phase 0 spikes come first. Every crate that draws uses the wgpu re-exported here, so the
//! whole app stays on the one pinned version (30, the same as TextureCraft's).

pub use wgpu;
