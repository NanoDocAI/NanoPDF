//! The crate's integration tests, linked into one test binary.

// Compile winit's scroll policy against its real event type, without a compositor. The vendored
// source (`winit_wayland_scroll`) names it as `crate::event`.
#[cfg(target_os = "linux")]
mod event {
    pub use winit::event::TouchPhase;
}

mod vendor_graph;
mod vendor_patches;
mod winit_wayland_scroll;
