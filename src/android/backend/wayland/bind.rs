use crate::core::config;
use smithay::reexports::wayland_server::ListeningSocket;
use std::error::Error;

pub fn bind_socket() -> Result<ListeningSocket, Box<dyn Error>> {
    let socket_path =
        config::guest_root().join("tmp").join(config::WAYLAND_SOCKET_NAME);
    let listener = ListeningSocket::bind_absolute(socket_path)?;
    Ok(listener)
}
