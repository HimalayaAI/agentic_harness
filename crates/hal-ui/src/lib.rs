//! HAL's terminal design system, ported from the reference renderer in
//! UI/hal-cli-ui/reference: a character grid (`term`), widgets (`kit`), the
//! yeti (`sprites`), the 3D logo boot (`logo3d`), and the screens. Pure: no
//! IO, no terminal. `hal-tui` draws these grids to the screen.

pub mod demo;
pub mod kit;
pub mod logo3d;
pub mod model;
pub mod policy;
pub mod profile;
pub mod pyrand;
pub mod screens;
pub mod sprites;
pub mod term;
pub mod theme;

pub use term::{Cell, Ink, Overlay, Rgb, Term};
