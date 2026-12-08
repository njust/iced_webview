# iced_webview

A webview widget for [iced](https://github.com/iced-rs/iced), powered by [wry](https://github.com/tauri-apps/wry).

Extracted from [`iced_palace`](https://github.com/hecrj/iced_palace).

```rust
use iced_webview::{self as webview, webview};

webview("https://iced.rs")
    .id("my-webview")
    .on_navigate(|url| url.domain() == Some("iced.rs"))
    .on_load(Message::Loaded)
    .on_error(Message::Errored);

// Run JavaScript in a webview by id:
webview::run("my-webview", "document.title").map(Message::Ran);
```

### Serving local content

A custom protocol serves pages without a web server, and IPC lets them talk
back:

```rust
webview(webview::protocol_url("preview", "index.html"))
    .id("preview")
    .custom_protocol("preview", |request| serve(request.uri().path()))
    .initialization_script("window.addEventListener('error', e => window.ipc.postMessage(e.message))")
    .on_navigate(|url| url.scheme() == "preview")
    .on_ipc(Message::Ipc)
    .incognito(true)
    .visible(!overlay_open);

webview::reload("preview");
```

Callbacks always report custom-protocol URLs as `scheme://localhost/...`,
also on Windows, where WebView2 serves them at `http://scheme.localhost/...`.

The webview is a native view on top of the iced window, so iced overlays
(menus, modals, toasts) cannot cover it: hide it with `visible(false)` while
they are open. Child webviews on Linux need X11.

Enable the `devtools` feature for `devtools(true)` and `webview::open_devtools`
in release builds.

## Examples

```sh
cargo run -p webview
cargo run -p preview
```
