mod client;
mod discovery;
mod preview;
mod types;

pub use client::{classify_connect_error, AlpacaClient, ConnectKind};
pub use discovery::{discover, DiscoveredDevice};
pub use preview::{PreviewFrame, PreviewSource};
pub use types::{
    camera_state_label, paired_channel, AlpacaError, CameraStatus, FocuserStatus, TelescopeStatus,
};
