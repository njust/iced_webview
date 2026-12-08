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

## Example

```sh
cargo run -p webview
```
