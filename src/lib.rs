//! A webview widget for iced, powered by [`wry`].
//!
//! Originally part of [`iced_palace`](https://github.com/hecrj/iced_palace).
//!
//! The webview is a native child view placed over the iced window, so it is
//! always drawn on top of iced content: hide it with [`Webview::visible`]
//! while an overlay (a menu, modal or toast) would cover its bounds.
use iced_core::layout;
use iced_core::mouse;
use iced_core::renderer;
use iced_core::widget;
use iced_core::window;
use iced_core::{Event, Layout, Length, Rectangle, Shell, Size, Widget};

use iced_runtime::Task;
use iced_runtime::futures::futures::channel::oneshot;
use iced_runtime::task;

use std::borrow::Cow;
use std::sync::Arc;

#[cfg(target_os = "macos")]
use std::cell::Cell;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

pub use cookie::Cookie;
pub use url::Url;
pub use wry::http;

pub type Error = Arc<wry::Error>;

/// Answers the requests of a custom protocol; see [`Webview::custom_protocol`].
pub type Protocol = Arc<
    dyn Fn(http::Request<Vec<u8>>) -> http::Response<Cow<'static, [u8]>> + Send + Sync + 'static,
>;

/// Creates a new [`Webview`] displaying the given [`Source`].
pub fn webview<'a, Message>(source: impl Into<Source<'a>>) -> Webview<'a, Message> {
    Webview::new(source)
}

/// The URL of `path` served by the custom protocol `scheme`, in the
/// `scheme://localhost/path` form every callback of this widget reports.
///
/// The widget translates it to the form the platform needs (WebView2 only
/// accepts `http://scheme.localhost/path`) when loading a [`Source::Url`].
/// Pages, though, see the platform's form as their own location, so links
/// inside a page should be relative.
pub fn protocol_url(scheme: &str, path: &str) -> String {
    format!("{scheme}://localhost/{}", path.trim_start_matches('/'))
}

pub struct Webview<'a, Message> {
    source: Source<'a>,
    width: Length,
    height: Length,
    headers: Cow<'a, header::Map>,
    cookies: Cow<'a, [Cookie]>,
    on_navigate: Option<Rc<dyn Fn(Url) -> bool>>,
    on_load: Option<Box<dyn Fn(Load) -> Message + 'a>>,
    on_error: Option<Box<dyn Fn(Error) -> Message + 'a>>,
    on_ipc: Option<Box<dyn Fn(Ipc) -> Message + 'a>>,
    id: Option<widget::Id>,
    data_directory: Option<PathBuf>,
    protocols: Vec<(String, Protocol)>,
    scripts: Vec<Cow<'a, str>>,
    incognito: bool,
    devtools: bool,
    visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source<'a> {
    Url(Cow<'a, str>),
    Html(Cow<'a, str>),
}

impl Source<'_> {
    fn to_static(&self) -> Source<'static> {
        match self {
            Source::Url(url) => Source::Url(Cow::Owned(url.clone().into_owned())),
            Source::Html(html) => Source::Html(Cow::Owned(html.clone().into_owned())),
        }
    }
}

impl From<String> for Source<'_> {
    fn from(url: String) -> Self {
        Source::Url(url.into())
    }
}

impl<'a> From<&'a str> for Source<'a> {
    fn from(url: &'a str) -> Self {
        Source::Url(Cow::Borrowed(url))
    }
}

/// A message a page sent with `window.ipc.postMessage(string)`.
///
/// Any script running in the page can send one, so treat its contents as
/// untrusted input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ipc {
    /// The URL of the page that sent the message, if it could be parsed.
    pub url: Option<Url>,
    pub body: String,
}

pub mod header {
    pub use wry::http::HeaderMap as Map;
    pub use wry::http::HeaderName as Name;
    pub use wry::http::HeaderValue as Value;

    pub use wry::http::header::COOKIE;
    pub use wry::http::header::ORIGIN;
    pub use wry::http::header::REFERER;
    pub use wry::http::header::REFERRER_POLICY;
    pub use wry::http::header::USER_AGENT;

    use std::borrow::Cow;

    pub trait IntoMap<'a> {
        fn into(self) -> Cow<'a, Map>;
    }

    impl<'a> IntoMap<'a> for Map {
        fn into(self) -> Cow<'a, Map> {
            Cow::Owned(self)
        }
    }

    impl<'a> IntoMap<'a> for &'a Map {
        fn into(self) -> Cow<'a, Map> {
            Cow::Borrowed(self)
        }
    }
}

pub mod cookie {
    pub use wry::cookie::CookieBuilder as Builder;
    pub use wry::cookie::SameSite;

    pub type Cookie = wry::cookie::Cookie<'static>;
    pub type Jar = Vec<Cookie>;

    use std::borrow::Cow;

    pub trait IntoJar<'a> {
        fn into(self) -> Cow<'a, [Cookie]>;
    }

    impl<'a> IntoJar<'a> for Jar {
        fn into(self) -> Cow<'a, [Cookie]> {
            Cow::Owned(self)
        }
    }

    impl<'a> IntoJar<'a> for &'a [Cookie] {
        fn into(self) -> Cow<'a, [Cookie]> {
            Cow::Borrowed(self)
        }
    }

    impl<'a> IntoJar<'a> for &'a Jar {
        fn into(self) -> Cow<'a, [Cookie]> {
            Cow::Borrowed(self)
        }
    }
}

impl<'a, Message> Webview<'a, Message> {
    pub fn new(source: impl Into<Source<'a>>) -> Self {
        Self {
            source: source.into(),
            width: Length::Fill,
            height: Length::Fill,
            headers: Cow::Owned(header::Map::default()),
            cookies: Cow::Owned(cookie::Jar::default()),
            on_navigate: None,
            on_load: None,
            on_error: None,
            on_ipc: None,
            id: None,
            data_directory: None,
            protocols: Vec::new(),
            scripts: Vec::new(),
            incognito: false,
            devtools: false,
            visible: true,
        }
    }

    pub fn id(mut self, id: impl Into<widget::Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    pub fn headers(mut self, headers: impl header::IntoMap<'a>) -> Self {
        self.headers = headers.into();
        self
    }

    pub fn cookies(mut self, cookies: impl cookie::IntoJar<'a>) -> Self {
        self.cookies = cookies.into();
        self
    }

    pub fn data_directory(mut self, data_directory: impl Into<PathBuf>) -> Self {
        self.data_directory = Some(data_directory.into());
        self
    }

    /// Decides whether a navigation, including of a frame, may proceed.
    /// Every navigation is allowed by default.
    ///
    /// The webview keeps the callback it was created with: later calls take
    /// effect only when the webview is recreated.
    pub fn on_navigate(mut self, on_navigate: impl Fn(Url) -> bool + 'static) -> Self {
        self.on_navigate = Some(Rc::new(on_navigate));
        self
    }

    pub fn on_load(mut self, on_load: impl Fn(Load) -> Message + 'a) -> Self {
        self.on_load = Some(Box::new(on_load));
        self
    }

    pub fn on_error(mut self, on_error: impl Fn(Error) -> Message + 'a) -> Self {
        self.on_error = Some(Box::new(on_error));
        self
    }

    /// Receives the messages pages send with `window.ipc.postMessage(string)`.
    ///
    /// Setting or removing it recreates the webview.
    pub fn on_ipc(mut self, on_ipc: impl Fn(Ipc) -> Message + 'a) -> Self {
        self.on_ipc = Some(Box::new(on_ipc));
        self
    }

    /// Serves the URLs of `scheme` with `handler`; see [`protocol_url`].
    ///
    /// The handler runs on the webview's thread, which is the main thread on
    /// some platforms, so it should answer quickly. Adding or removing a
    /// protocol recreates the webview; the webview keeps the handler it was
    /// created with.
    pub fn custom_protocol(
        mut self,
        scheme: impl Into<String>,
        handler: impl Fn(http::Request<Vec<u8>>) -> http::Response<Cow<'static, [u8]>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.protocols.push((scheme.into(), Arc::new(handler)));
        self
    }

    /// Runs `script` in the main frame of every page before its own scripts.
    ///
    /// Changing the scripts recreates the webview.
    pub fn initialization_script(mut self, script: impl Into<Cow<'a, str>>) -> Self {
        self.scripts.push(script.into());
        self
    }

    /// Keeps cookies, storage and caches in memory only, so nothing persists
    /// once the webview is gone. Changing it recreates the webview.
    pub fn incognito(mut self, incognito: bool) -> Self {
        self.incognito = incognito;
        self
    }

    /// Enables the web inspector; see `open_devtools`. Release builds also
    /// need this crate's `devtools` feature. Changing it recreates the webview.
    pub fn devtools(mut self, devtools: bool) -> Self {
        self.devtools = devtools;
        self
    }

    /// Shows or hides the webview without discarding its page.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// What a webview was created with; a change recreates the webview.
struct Config {
    source: Source<'static>,
    headers: header::Map,
    cookies: cookie::Jar,
    data_directory: Option<PathBuf>,
    protocols: Vec<String>,
    scripts: Vec<String>,
    incognito: bool,
    devtools: bool,
    ipc: bool,
}

impl Config {
    fn new<Message>(webview: &Webview<'_, Message>) -> Self {
        Self {
            source: webview.source.to_static(),
            headers: webview.headers.clone().into_owned(),
            cookies: webview.cookies.clone().into_owned(),
            data_directory: webview.data_directory.clone(),
            protocols: webview
                .protocols
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            scripts: webview
                .scripts
                .iter()
                .map(|script| script.clone().into_owned())
                .collect(),
            incognito: webview.incognito,
            devtools: webview.devtools,
            ipc: webview.on_ipc.is_some(),
        }
    }

    fn matches<Message>(&self, webview: &Webview<'_, Message>) -> bool {
        self.source == webview.source
            && &self.headers == webview.headers.as_ref()
            && self.cookies == webview.cookies.as_ref()
            && self.data_directory == webview.data_directory
            && self
                .protocols
                .iter()
                .eq(webview.protocols.iter().map(|(name, _)| name))
            && self
                .scripts
                .iter()
                .map(String::as_str)
                .eq(webview.scripts.iter().map(AsRef::as_ref))
            && self.incognito == webview.incognito
            && self.devtools == webview.devtools
            && self.ipc == webview.on_ipc.is_some()
    }
}

/// Events collected by wry's callbacks until the next [`Event::Waken`].
#[derive(Default)]
struct Events {
    loads: Vec<Load>,
    ipc: Vec<Ipc>,
}

#[allow(clippy::large_enum_variant)]
enum State {
    New,
    Ready {
        webview: wry::WebView,
        config: Config,
        bounds: Rectangle,
        visible: bool,
        events: Rc<RefCell<Events>>,
        #[cfg(target_os = "macos")]
        cursor: Rc<Cell<Option<String>>>,
        #[cfg(target_os = "macos")]
        interaction: mouse::Interaction,
    },
    Errored,
}

impl<Message> widget::Meta for Webview<'_, Message> {}

impl<Message> Webview<'_, Message> {
    fn create<Renderer: iced_core::Renderer>(
        &self,
        bounds: Rectangle,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
    ) -> Result<State, wry::Error> {
        let scale = renderer.scale().unwrap_or_default();
        let events = Rc::new(RefCell::new(Events::default()));
        let protocols: Rc<[String]> = self
            .protocols
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        #[cfg(target_os = "macos")]
        let cursor = Rc::new(Cell::new(None));

        let mut context = wry::WebContext::new(self.data_directory.clone());
        let mut webview = wry::WebViewBuilder::new_with_web_context(&mut context)
            .with_headers(self.headers.clone().into_owned())
            .with_bounds(into_rect(bounds, scale.total()))
            .with_visible(self.visible)
            // A webview is created whenever its widget is laid out anew, such
            // as when it moves elsewhere in the layout: taking the keyboard
            // then would leave the window's widgets without key presses, and
            // clicking them does not give it back on Windows. Use [`focus`].
            .with_focused(false)
            .with_incognito(self.incognito)
            .with_devtools(self.devtools);

        if let Some(on_navigate) = self.on_navigate.clone() {
            let protocols = protocols.clone();

            webview = webview.with_navigation_handler(move |url| {
                parse_url(&url, &protocols).is_some_and(|url| on_navigate(url))
            });
        }

        for (name, handler) in &self.protocols {
            let handler = handler.clone();

            webview =
                webview.with_custom_protocol(name.clone(), move |_id, request| handler(request));
        }

        for script in &self.scripts {
            webview = webview.with_initialization_script(script.as_ref());
        }

        if self.on_load.is_some() {
            let events = events.clone();
            let protocols = protocols.clone();
            let waker = shell.waker().clone();

            webview = webview.with_on_page_load_handler(move |event, url| {
                let Some(url) = parse_url(&url, &protocols) else {
                    return;
                };

                events.borrow_mut().loads.push(match event {
                    wry::PageLoadEvent::Started => Load::Started(url),
                    wry::PageLoadEvent::Finished => Load::Finished(url),
                });

                waker.wake();
            });
        }

        let ipc = self.on_ipc.is_some();

        if ipc || cfg!(target_os = "macos") {
            let events = events.clone();
            let protocols = protocols.clone();
            let waker = shell.waker().clone();
            #[cfg(target_os = "macos")]
            let cursor = cursor.clone();

            webview = webview.with_ipc_handler(move |request| {
                let url = parse_url(&request.uri().to_string(), &protocols);
                let body = request.into_body();

                #[cfg(target_os = "macos")]
                if let Some(value) = body.strip_prefix(CURSOR_PREFIX) {
                    let _ = cursor.replace(Some(value.to_owned()));
                    return;
                }

                if ipc {
                    events.borrow_mut().ipc.push(Ipc { url, body });
                    waker.wake();
                }
            });
        }

        if let Some(user_agent) = self
            .headers
            .get(header::USER_AGENT)
            .map(header::Value::to_str)
            .and_then(Result::ok)
        {
            webview = webview.with_user_agent(user_agent);
        }

        #[cfg(target_os = "macos")]
        let webview = webview.with_initialization_script(CURSOR_TRACKING);

        let webview = webview.build_as_child(&shell.window())?;

        for cookie in self.cookies.iter() {
            let _ = webview.set_cookie(cookie);
        }

        let _ = webview.zoom(f64::from(scale.application));

        let _ = match &self.source {
            Source::Url(url) => webview.load_url(&platform_url(url, &protocols)),
            Source::Html(html) => webview.load_html(html),
        };

        Ok(State::Ready {
            webview,
            config: Config::new(self),
            bounds,
            visible: self.visible,
            events,
            #[cfg(target_os = "macos")]
            cursor,
            #[cfg(target_os = "macos")]
            interaction: mouse::Interaction::None,
        })
    }
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Webview<'a, Message>
where
    Message: 'a,
    Renderer: iced_core::Renderer,
{
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<State>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(State::New)
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        _renderer: &Renderer,
        limits: &iced_core::layout::Limits,
    ) {
        tree.size = layout::atomic(limits, self.width, self.height);
    }

    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &Event,
        layout: Layout,
        _cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            let state = tree.state.downcast_mut::<State>();
            let scale = renderer.scale().unwrap_or_default();

            match state {
                State::Errored => {
                    // Do nothing
                }
                State::Ready {
                    webview,
                    config,
                    bounds,
                    visible,
                    ..
                } if config.matches(self) => {
                    let new_bounds = layout.bounds();

                    if *bounds != new_bounds {
                        let _ = webview.set_bounds(into_rect(new_bounds, scale.total()));
                        let _ = webview.zoom(f64::from(scale.application));

                        *bounds = new_bounds;
                    }

                    if *visible != self.visible {
                        let _ = webview.set_visible(self.visible);

                        *visible = self.visible;
                    }
                }
                _ => {
                    // Drop the previous webview before creating its successor.
                    *state = State::New;

                    match self.create(layout.bounds(), renderer, shell) {
                        Ok(ready) => *state = ready,
                        Err(error) => {
                            if let Some(on_error) = &self.on_error {
                                shell.publish(on_error(Arc::new(error)));
                            }

                            *state = State::Errored;
                        }
                    }
                }
            }
        }

        #[cfg(target_os = "macos")]
        if let Event::Mouse(_) = event {
            let state = tree.state.downcast_mut::<State>();

            let State::Ready {
                cursor,
                interaction,
                ..
            } = state
            else {
                return;
            };

            if let Some(cursor) = cursor.take() {
                *interaction = match cursor.as_str() {
                    "pointer" => mouse::Interaction::Pointer,
                    "ew-resize" => mouse::Interaction::ResizingHorizontally,
                    "text" => mouse::Interaction::Text,
                    _ => mouse::Interaction::None,
                };
            }
        }

        if let Event::Waken = event {
            let state = tree.state.downcast_mut::<State>();

            let State::Ready { events, .. } = state else {
                return;
            };

            let Events { loads, ipc } = std::mem::take(&mut *events.borrow_mut());

            if let Some(on_load) = &self.on_load {
                for load in loads {
                    shell.publish(on_load(load));
                }
            }

            if let Some(on_ipc) = &self.on_ipc {
                for message in ipc {
                    shell.publish(on_ipc(message));
                }
            }
        }
    }

    fn draw(
        &self,
        _tree: &widget::Tree,
        _renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        _layout: Layout,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        // This is a no-op.
        // `wry` handles drawing for us in a child window
    }

    fn mouse_interaction(
        &self,
        _tree: &widget::Tree,
        _layout: Layout,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        #[cfg(target_os = "macos")]
        {
            if !_cursor.is_over(_layout.bounds()) {
                return mouse::Interaction::None;
            }

            let State::Ready {
                interaction,
                visible: true,
                ..
            } = _tree.state.downcast_ref::<State>()
            else {
                return mouse::Interaction::None;
            };

            *interaction
        }

        #[cfg(not(target_os = "macos"))]
        mouse::Interaction::None
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout,
        _viewport: &Rectangle,
        _renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.custom(
            self.id.as_ref(),
            layout.bounds(),
            tree.state.downcast_mut::<State>() as _,
        );
    }
}

/// Runs JavaScript in the webview with the given id and returns its result
/// as JSON, or an empty string if there is no such webview.
pub fn run(target: impl Into<widget::Id>, javascript: impl Into<String>) -> Task<String> {
    let javascript = javascript.into();

    with_webview(target, move |webview, sender| {
        use std::sync::Mutex;

        let sender = Mutex::new(Some(sender));

        let _ = webview.evaluate_script_with_callback(&javascript, move |result| {
            let Some(sender) = sender.lock().ok().as_deref_mut().and_then(Option::take) else {
                return;
            };

            let _ = sender.send(result);
        });
    })
}

/// Reloads the page of the webview with the given id.
pub fn reload(target: impl Into<widget::Id>) -> Task<()> {
    with_webview(target, |webview, sender| {
        let _ = webview.reload();
        let _ = sender.send(());
    })
}

/// Moves keyboard focus into the webview with the given id.
pub fn focus(target: impl Into<widget::Id>) -> Task<()> {
    with_webview(target, |webview, sender| {
        let _ = webview.focus();
        let _ = sender.send(());
    })
}

/// Moves keyboard focus from the webview with the given id back to the
/// window, so iced widgets receive key presses again.
pub fn focus_parent(target: impl Into<widget::Id>) -> Task<()> {
    with_webview(target, |webview, sender| {
        let _ = webview.focus_parent();
        let _ = sender.send(());
    })
}

/// Opens the web inspector of the webview with the given id, if it was
/// created with [`Webview::devtools`].
#[cfg(any(debug_assertions, feature = "devtools"))]
pub fn open_devtools(target: impl Into<widget::Id>) -> Task<()> {
    with_webview(target, |webview, sender| {
        webview.open_devtools();
        let _ = sender.send(());
    })
}

/// Calls `f` with the ready webview that has the given id. The task
/// produces what `f` sends, or the default value if there is no such
/// webview or `f` drops the sender.
fn with_webview<T>(
    target: impl Into<widget::Id>,
    f: impl FnOnce(&wry::WebView, oneshot::Sender<T>) + Send + 'static,
) -> Task<T>
where
    T: Default + Send + 'static,
{
    type Callback<T> = Box<dyn FnOnce(&wry::WebView, oneshot::Sender<T>) + Send>;

    struct WithWebview<T> {
        target: widget::Id,
        callback: Option<(Callback<T>, oneshot::Sender<T>)>,
    }

    impl<T: Send, O> widget::Operation<O> for WithWebview<T> {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn widget::Operation<O>)) {
            if self.callback.is_some() {
                operate(self);
            }
        }

        fn custom(
            &mut self,
            id: Option<&widget::Id>,
            _bounds: Rectangle,
            state: &mut dyn std::any::Any,
        ) {
            if id != Some(&self.target) {
                return;
            }

            let Some(State::Ready { webview, .. }) = state.downcast_ref::<State>() else {
                return;
            };

            if let Some((callback, sender)) = self.callback.take() {
                callback(webview, sender);
            }
        }
    }

    let (sender, receiver) = oneshot::channel();

    let operate = task::widget(WithWebview {
        target: target.into(),
        callback: Some((Box::new(f), sender)),
    });

    let receive = Task::future(async move { receiver.await.unwrap_or_default() });

    Task::batch([operate, receive])
}

/// Whether custom protocols are served at `http://scheme.localhost/...`:
/// WebView2 cannot navigate to custom schemes, so wry uses that form there.
const WORKAROUND: bool = cfg!(target_os = "windows");

/// Translates a `scheme://...` URL of a custom protocol to the form the
/// platform navigates to.
fn platform_url<'u>(url: &'u str, protocols: &[String]) -> Cow<'u, str> {
    if WORKAROUND {
        to_workaround(url, protocols)
    } else {
        Cow::Borrowed(url)
    }
}

/// Parses a URL reported by the platform, translating the form a custom
/// protocol is served at back to `scheme://...`.
fn parse_url(url: &str, protocols: &[String]) -> Option<Url> {
    if WORKAROUND {
        Url::parse(&from_workaround(url, protocols)).ok()
    } else {
        Url::parse(url).ok()
    }
}

/// `scheme://rest` to `http://scheme.rest`, for a registered scheme.
fn to_workaround<'u>(url: &'u str, protocols: &[String]) -> Cow<'u, str> {
    for protocol in protocols {
        if let Some(rest) = url
            .strip_prefix(protocol.as_str())
            .and_then(|rest| rest.strip_prefix("://"))
        {
            return Cow::Owned(format!("http://{protocol}.{rest}"));
        }
    }

    Cow::Borrowed(url)
}

/// `http://scheme.rest` to `scheme://rest`, for a registered scheme.
fn from_workaround<'u>(url: &'u str, protocols: &[String]) -> Cow<'u, str> {
    for protocol in protocols {
        if let Some(rest) = url
            .strip_prefix("http://")
            .and_then(|rest| rest.strip_prefix(protocol.as_str()))
            .and_then(|rest| rest.strip_prefix('.'))
        {
            return Cow::Owned(format!("{protocol}://{rest}"));
        }
    }

    Cow::Borrowed(url)
}

fn into_rect(bounds: Rectangle, scale_factor: f32) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::Position::Physical(wry::dpi::PhysicalPosition::new(
            (bounds.x * scale_factor) as i32,
            (bounds.y * scale_factor) as i32,
        )),
        size: wry::dpi::Size::Physical(wry::dpi::PhysicalSize::new(
            (bounds.width * scale_factor) as u32,
            (bounds.height * scale_factor) as u32,
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Load {
    Started(Url),
    Finished(Url),
}

/// Marks the IPC messages of [`CURSOR_TRACKING`], so they are not reported
/// through [`Webview::on_ipc`].
#[cfg(target_os = "macos")]
const CURSOR_PREFIX: &str = "\u{1}iced_webview:cursor:";

#[cfg(target_os = "macos")]
const CURSOR_TRACKING: &str = r#"
function getEffectiveCursor(el) {
    let current = el;

    while (current) {
        // Explicit link detection
        if (current.closest && current.closest("a[href]")) {
            return "pointer";
        }

        if (current.closest && current.closest("input")) {
            return "text";
        }

        const style = getComputedStyle(current);
        if (style.cursor && style.cursor !== "auto") {
            return style.cursor;
        }

        current = current.parentElement;
    }

    return "default";
}

document.addEventListener("mouseover", (e) => {
    const cursor = getEffectiveCursor(e.target);
    window.ipc.postMessage("\u0001iced_webview:cursor:" + cursor);
});
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_urls_round_trip() {
        let protocols = vec!["preview".to_owned()];
        let url = protocol_url("preview", "/index.html");

        assert_eq!(url, "preview://localhost/index.html");

        let native = platform_url(&url, &protocols);

        assert_eq!(
            parse_url(&native, &protocols).map(String::from).as_deref(),
            Some("preview://localhost/index.html")
        );
    }

    #[test]
    fn workaround_urls_round_trip() {
        let protocols = vec!["preview".to_owned()];
        let url = "preview://localhost/dir/index.html?x=1#top";
        let native = to_workaround(url, &protocols);

        assert_eq!(native, "http://preview.localhost/dir/index.html?x=1#top");
        assert_eq!(from_workaround(&native, &protocols), url);
        assert_eq!(
            from_workaround("http://example.com/", &protocols),
            "http://example.com/"
        );
        assert_eq!(
            to_workaround("https://iced.rs", &protocols),
            "https://iced.rs"
        );
    }

    #[test]
    fn other_urls_are_unchanged() {
        let protocols = vec!["preview".to_owned()];

        assert_eq!(
            platform_url("https://iced.rs", &protocols),
            "https://iced.rs"
        );
        assert_eq!(
            parse_url("https://iced.rs/", &protocols).map(String::from),
            Some("https://iced.rs/".to_owned())
        );
    }
}
