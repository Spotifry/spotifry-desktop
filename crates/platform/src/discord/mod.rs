//! Shows the playing song on the Discord profile over the local Discord IPC.

pub mod activity;
pub mod ipc;
pub mod presence;

pub use activity::Activity;
pub use ipc::Ipc;
pub use presence::spawn_presence;
