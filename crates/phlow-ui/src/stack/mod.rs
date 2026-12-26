//! GPUI-free upright cover stack core: geometry, motion, input, the controller
//! that ties them together, the edge dissolve, and the streaming of covers.

pub mod budget;
pub mod edges;
pub mod geometry;
pub mod input;
pub mod motion;
pub mod rail;
pub mod stream;

pub use budget::{
    DEFAULT_CPU_BUDGET, DEFAULT_FRAME_UPLOAD_BUDGET, DEFAULT_TEXTURE_BUDGET, SpriteId, SpriteKind,
    UploadBudget,
};
pub use edges::{Backdrop, EdgeBand, Ground, edge_bands, edge_ramp};
pub use geometry::{
    DEFAULT_COVER_RADIUS, Sleeve, StackPose, hit, mounted_span, paint_order, place, spot_rects, veil,
};
pub(crate) use geometry::snap;
pub use input::{
    DRAG_HOLD_MS, DRAG_THRESHOLD_PX, Drag, FLING_PROJECTION_SECS, MAX_FLING_VELOCITY,
    PIXEL_STEP_PX, PointerOutcome, Release, SCROLL_LINES, ScrollPhase, TAP_PLAY_TOLERANCE,
    TOUCH_IDLE_MS, TouchOutcome, TouchScroll, WHEEL_MAX_STEPS, WHEEL_RESET_MS, Wheel,
    dominant_axis, drag_unit,
};
pub use motion::{
    CoverMotion, DEFAULT_OMEGA, JUMP_THRESHOLD, MAX_DT, SLEEP_ERROR, SLEEP_VELOCITY,
    omega_from_stiffness,
};
pub use rail::{CoverStack, GHOST_FADE, MotionStyle};
pub use stream::{Baked, CoverStream, DEFAULT_IDLE_TEXTURES, Job, Limits, Painted, Plan, Reach, SIDE_BYTES, Sprite};
