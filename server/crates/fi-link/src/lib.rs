//! Private lobbies on their creator's PC.
//!
//! | Module | What |
//! | --- | --- |
//! | [`wire`] | The frames between a hosting PC and the relay, and what both check of a FIUP proof |
//! | [`relay`] | The server's side: shows each side the other's address and carries who cannot connect |
//! | [`edge`] | The hosting PC's side: one public socket in front of an engine on loopback |

pub mod edge;
pub mod relay;
pub mod wire;
