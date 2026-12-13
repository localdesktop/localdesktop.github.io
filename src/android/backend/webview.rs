use crate::android::proot::setup::Reporter;
use std::thread;
use websocket::sync::Server;
use websocket::OwnedMessage;

pub enum ErrorVariant {
    None,
    Unsupported,
}

pub struct WebviewBackend {
    pub socket_port: u16,
    pub error: ErrorVariant,
}

impl WebviewBackend {
    pub fn unsupported() -> Self {
        Self {
            socket_port: 0,
            error: ErrorVariant::Unsupported,
        }
    }

    /// Serves the setup screen: the state as it changes, and its "Try again" button.
    pub fn build(reporter: Reporter) -> Self {
        let server = Server::bind("127.0.0.1:0").expect("Failed to bind socket");
        let socket_port = server.local_addr().unwrap().port();

        thread::spawn(move || {
            for request in server.filter_map(Result::ok) {
                if !request.protocols().contains(&"rust-websocket".to_string()) {
                    let _ = request.reject();
                    continue;
                }
                let Ok(client) = request.use_protocol("rust-websocket").accept() else {
                    continue;
                };
                let Ok((mut receiver, sender)) = client.split() else {
                    continue;
                };
                log::info!("Setup screen connected");
                reporter.attach(sender);

                let reporter = reporter.clone();
                thread::spawn(move || {
                    for message in receiver.incoming_messages() {
                        match message {
                            Ok(OwnedMessage::Text(text)) if text == "retry" => reporter.retry(),
                            Ok(OwnedMessage::Close(_)) | Err(_) => break,
                            _ => {}
                        }
                    }
                });
            }
        });

        Self {
            socket_port,
            error: ErrorVariant::None,
        }
    }
}
