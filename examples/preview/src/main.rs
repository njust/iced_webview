//! Previews a small site served by a custom protocol.
//!
//! The page reports its console errors over IPC, navigation is kept inside
//! the protocol, and the buttons hide, show and reload the webview.
//!
//! With `PREVIEW_SMOKE=1` the example checks these features by itself,
//! prints what it observed and exits.
use iced::widget::{button, column, row, text};
use iced::{Font, Task, Widget};
use iced_webview::{self as webview, http, webview};

use std::borrow::Cow;

const ID: &str = "preview";
const SCHEME: &str = "preview";

const INDEX: &str = r#"<!DOCTYPE html>
<html>
<head><link rel="stylesheet" href="style.css"></head>
<body>
<h1>Mockup</h1>
<button onclick="window.ipc.postMessage(JSON.stringify({type: 'click'}))">Send IPC</button>
<a href="https://example.com">External link (blocked)</a>
<script>console.error("a reported error");</script>
</body>
</html>"#;

const STYLE: &str = "h1 { color: rgb(200, 30, 30); }";

/// Reports console errors and uncaught exceptions to the host.
const CONSOLE_CAPTURE: &str = r#"
(() => {
    const send = (level, message) =>
        window.ipc.postMessage(JSON.stringify({ type: "console", level, message: String(message) }));
    const error = console.error;
    console.error = (...args) => { send("error", args.join(" ")); error(...args); };
    window.addEventListener("error", (e) => send("exception", e.message));
})();
"#;

fn main() -> iced::Result {
    iced::application(Preview::new, Preview::update, Preview::view).run()
}

struct Preview {
    visible: bool,
    smoke: bool,
    reloads: usize,
}

#[derive(Debug, Clone)]
enum Message {
    Loaded(webview::Load),
    Errored(webview::Error),
    Ipc(webview::Ipc),
    Ran(String),
    ToggleVisible,
    Reload,
    Reloaded(()),
}

impl Preview {
    fn new() -> Self {
        Self {
            visible: true,
            smoke: std::env::var_os("PREVIEW_SMOKE").is_some(),
            reloads: 0,
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Loaded(load) => {
                println!("load: {load:?}");

                let webview::Load::Finished(_) = load else {
                    return Task::none();
                };

                if !self.smoke {
                    return Task::none();
                }

                // The stylesheet came from the protocol if the heading is red.
                // Then try to leave the protocol, which `on_navigate` denies.
                webview::run(
                    ID,
                    "(() => { \
                        const color = getComputedStyle(document.querySelector('h1')).color; \
                        location.href = 'https://example.com'; \
                        return color + ' at ' + location.protocol; \
                    })()",
                )
                .map(Message::Ran)
            }
            Message::Errored(error) => {
                println!("error: {error}");

                if self.smoke {
                    iced::exit()
                } else {
                    Task::none()
                }
            }
            Message::Ipc(ipc) => {
                println!(
                    "ipc from {}: {}",
                    ipc.url.as_ref().map_or("?", |url| url.as_str()),
                    ipc.body
                );

                Task::none()
            }
            Message::Ran(result) => {
                println!("ran: {result}");

                if !self.smoke {
                    return Task::none();
                }

                if self.reloads == 0 {
                    self.reloads += 1;
                    self.visible = false;

                    webview::reload(ID).map(Message::Reloaded)
                } else {
                    // Still on the protocol after the denied navigation.
                    webview::run(ID, "location.href").map(|href| {
                        println!("location after navigating away: {href}");

                        Message::Reloaded(())
                    })
                }
            }
            Message::ToggleVisible => {
                self.visible = !self.visible;

                Task::none()
            }
            Message::Reload => webview::reload(ID).map(Message::Reloaded),
            Message::Reloaded(()) => {
                if self.smoke && self.reloads > 1 {
                    return iced::exit();
                }

                if self.smoke {
                    self.reloads += 1;
                    println!("reloaded while hidden");
                }

                Task::none()
            }
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![
            row![
                text("Preview").font(Font::MONOSPACE),
                button(if self.visible { "Hide" } else { "Show" }).on_press(Message::ToggleVisible),
                button("Reload").on_press(Message::Reload),
            ]
            .spacing(10),
            webview(webview::protocol_url(SCHEME, "index.html"))
                .id(ID)
                .custom_protocol(SCHEME, serve)
                .initialization_script(CONSOLE_CAPTURE)
                .on_navigate(|url| url.scheme() == SCHEME)
                .on_load(Message::Loaded)
                .on_ipc(Message::Ipc)
                .on_error(Message::Errored)
                .incognito(true)
                .visible(self.visible)
        ]
        .spacing(20)
        .padding(20)
    }
}

fn serve(request: http::Request<Vec<u8>>) -> http::Response<Cow<'static, [u8]>> {
    let (status, content_type, body) = match request.uri().path() {
        "/" | "/index.html" => (200, "text/html; charset=utf-8", INDEX),
        "/style.css" => (200, "text/css", STYLE),
        _ => (404, "text/plain", "not found"),
    };

    http::Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, content_type)
        .body(Cow::Borrowed(body.as_bytes()))
        .expect("valid response")
}
