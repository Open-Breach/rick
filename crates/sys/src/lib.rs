//! The system calls and pure helpers a plugin links for itself.
//!
//! A plugin asks the host for what belongs to the desktop, such as the
//! trash or the keychain (`ext::Host`). What is plain computation, or a
//! file system call that needs nobody's leave, is here instead: a plugin
//! links it without the desktop's libraries, which stay behind `platform`.
//! The kernel uses the same code, through `platform`, which re-exports the
//! modules.
//!
//! - [`paths`] converts between [`VPath`](types::VPath) and
//!   [`std::path::Path`], and `file://` URIs;
//! - [`fs`] holds the file system fast paths no portable API offers: the
//!   bulk directory reader, the native copy, allocated sizes and extent
//!   sharing, links, mode bits and the names a file system refuses;
//! - [`process`] keeps a helper's console window closed and asks whether
//!   the shell in a console has handed its terminal to a job;
//! - [`sevenzip`] binds the 7-Zip library (`7z.so`, `7z.dll`) at run time
//!   for the disk images, whose formats [`ImageFormat`] names;
//! - [`heif`] binds `libheif` at run time for the HEIC photos;
//! - [`agent`] opens the SSH agent's socket, a Unix socket or the OpenSSH
//!   named pipe;
//! - [`command_block`] finds the block of the `rick` command in Rick's
//!   shell files.
//!
//! Like `platform`, of which it is the part without a desktop, this crate
//! may hold `unsafe` and `cfg(target_os)`; every `unsafe` block carries a
//! `// SAFETY:` comment.

// The part of the OS layer a plugin links: FFI lives here and in
// `platform`.
#![allow(unsafe_code)]

pub mod agent;
pub mod command_block;
pub mod fs;
pub mod heif;
mod image_format;
pub mod paths;
pub mod process;
pub mod sevenzip;

pub use image_format::ImageFormat;
