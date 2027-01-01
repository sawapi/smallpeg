//! Reading the JPEG XL files this crate writes.
//!
//! Only what [`super`] writes, in this version or an earlier one, is read:
//! a few of the format's many tools. Everything else is
//! [`Unsupported`](crate::Error::Unsupported), never guessed at, as
//! nothing in a file would show a wrong guess.

mod bits;
mod entropy;
mod frame;
mod modular;
