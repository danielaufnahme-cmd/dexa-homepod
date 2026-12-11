//! Wire protocol between the Dexa HomePod and the PC companion.
//!
//! Types only: no I/O, no async. See `README.md` for the endpoints and the
//! message flow.
//!
//! * PC -> HomePod: [`ToHomepod`] frames, `POST /api/link/event`.
//! * HomePod -> PC: [`ToPc`] frames, one JSON object per line on the long-lived
//!   `GET /api/link/stream` response.
//!
//! Every message travels inside a [`Frame`] that carries the protocol version
//! [`PROTOCOL_VERSION`]. Unknown fields are ignored, so adding an optional
//! field is not a breaking change; adding or changing a variant bumps the
//! version.
//!
//! Version handling: new variants are additive and keep `PROTOCOL_VERSION` at 1.
//! A receiver that does not know a variant logs "malformed frame" and carries
//! on (companion: `ignoring bad frame`; HomePod: answers 400 to that one POST),
//! so old and new builds keep working together; the new feature just does
//! nothing until both sides are updated. Added after 1.0: [`ToHomepod::MicInUse`],
//! [`ToPc::SetClipboard`], [`ToPc::OpenUrl`].

mod consts;
mod frame;
mod payload;
mod status;
#[cfg(test)]
mod tests;
mod to_homepod;
mod to_pc;

pub use consts::*;
pub use frame::{decode_line, encode_line, Frame, LinkError};
pub use payload::{cap_clipboard, decode_png, encode_png, valid_open_url};
pub use status::{ClipEntry, DropKind, HomepodStatus, NowPlaying, RepoSync};
pub use to_homepod::ToHomepod;
pub use to_pc::ToPc;
