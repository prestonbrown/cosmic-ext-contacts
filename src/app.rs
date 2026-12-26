//! The window: header, sidebar, list, card, settings drawer, keys, and the link to EDS and the photo threads.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use contacts_core::{ContactId, Heading, Kind};
use cosmic::app::{Core, Task};
use cosmic::cosmic_config;
use cosmic::iced::Subscription;
use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::event::{self, Event as IcedEvent};
use cosmic::iced::keyboard;
use cosmic::iced::widget::scrollable::{AbsoluteOffset, Viewport};
use cosmic::widget;
use cosmic::widget::menu::{self, KeyBind};
use cosmic::widget::toaster::{Toast, ToastId, Toasts};
use cosmic::{Application, Element};
use eds::Event;

use crate::accounts;
use crate::actions::{Handlers, Launch};
use crate::card::{self, CardView};
use crate::edit_app::{EditHost, EditMsg};
use crate::fl;
use crate::layers::Top;
use crate::layout::{self, Divider, Layout, Pane, Zone};
use crate::menus::Menus;
use crate::photos::{self, Cache, Loader, Source};
use crate::probe;
use crate::settings::{self, Config, NameOrder, SortBy};
use crate::state::{Nav, State};
use crate::undo_toast::{About, UndoToasts};
use crate::view;

/// The window's first width, before the compositor says otherwise.
pub const DEFAULT_SIZE: (f32, f32) = (1080.0, 720.0);
/// Height of the header bar, used until the list reports its own size.
const HEADER_H: f32 = 48.0;
/// Row photo side in logical pixels, and the card photo's.
pub const ROW_PHOTO: f32 = 36.0;
pub const CARD_PHOTO: f32 = 96.0;
/// Events from EDS are held until this long passes with none, or `EVENT_WINDOW_MAX` since the first.
const EVENT_QUIET: Duration = Duration::from_millis(20);
const EVENT_WINDOW_MAX: Duration = Duration::from_millis(100);
/// A pause before "Loading contacts…" appears.
const LOADING_LABEL_AFTER: Duration = Duration::from_millis(300);
const RESCROLL_AFTER: Duration = Duration::from_millis(80);
/// How long a `show` request waits for a book that has not appeared.
const SHOW_WAIT: Duration = Duration::from_secs(8);

static EVENTS: Mutex<Option<eds::Receiver<Event>>> = Mutex::new(None);

/// What the command line asked for.
#[derive(Clone, Debug, Default)]
pub struct Flags {
    pub show: Option<ContactId>,
}

/// The one command the window takes from a second start.
#[derive(Clone, Debug)]
pub struct ShowCommand;

impl std::fmt::Display for ShowCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("show")
    }
}

/// The flags in the form the single-instance hand-over wants.
pub struct Cli {
    pub flags: Flags,
    command: Option<ShowCommand>,
    args: Vec<String>,
}

impl Cli {
    pub fn show(book: &str, uid: &str) -> Cli {
        Cli {
            flags: Flags {
                show: Some(ContactId::new(book, uid)),
            },
            command: Some(ShowCommand),
            args: vec![book.to_string(), uid.to_string()],
        }
    }

    pub fn none() -> Cli {
        Cli {
            flags: Flags::default(),
            command: None,
            args: Vec::new(),
        }
    }
}

impl cosmic::app::CosmicFlags for Cli {
    type SubCommand = ShowCommand;
    type Args = Vec<String>;

    fn action(&self) -> Option<&ShowCommand> {
        self.command.as_ref()
    }

    fn args(&self) -> Vec<&str> {
        self.args.iter().map(String::as_str).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MenuAction {
    Find,
    ToggleSidebar,
    NextPane,
    Previous,
    Next,
    First,
    Last,
    PageUp,
    PageDown,
    Settings,
    CloseWindow,
    Quit,
    Edit,
    NewContact,
    Save,
    Delete,
    Undo,
    Redo,
    Unsaved,
    CopyVcard,
    Export,
    Accounts,
    Import,
    Shortcuts,
    About,
}

impl menu::Action for MenuAction {
    type Message = Message;

    fn message(&self) -> Message {
        Message::Menu(*self)
    }
}

/// Every key the viewer answers, each also reachable from a menu.
pub fn keybinds() -> HashMap<KeyBind, MenuAction> {
    use menu::key_bind::Modifier::{Ctrl, Shift};
    let named = |n: Named| Key::Named(n);
    let ch = |c: &str| Key::Character(c.into());
    let mut m = HashMap::new();
    let mut bind = |mods: Vec<menu::key_bind::Modifier>, key: Key, a: MenuAction| {
        m.insert(
            KeyBind {
                modifiers: mods,
                key,
            },
            a,
        );
    };
    bind(vec![Ctrl], ch("f"), MenuAction::Find);
    bind(vec![], named(Named::F9), MenuAction::ToggleSidebar);
    bind(vec![], named(Named::F6), MenuAction::NextPane);
    bind(vec![], named(Named::ArrowUp), MenuAction::Previous);
    bind(vec![], named(Named::ArrowDown), MenuAction::Next);
    bind(vec![], named(Named::Home), MenuAction::First);
    bind(vec![], named(Named::End), MenuAction::Last);
    bind(vec![], named(Named::PageUp), MenuAction::PageUp);
    bind(vec![], named(Named::PageDown), MenuAction::PageDown);
    bind(vec![Ctrl], ch(","), MenuAction::Settings);
    bind(vec![Ctrl], ch("w"), MenuAction::CloseWindow);
    bind(vec![Ctrl], ch("q"), MenuAction::Quit);
    bind(vec![Ctrl], ch("e"), MenuAction::Edit);
    bind(vec![Ctrl], ch("n"), MenuAction::NewContact);
    bind(vec![Ctrl], ch("s"), MenuAction::Save);
    bind(vec![], named(Named::Delete), MenuAction::Delete);
    bind(vec![Ctrl], ch("z"), MenuAction::Undo);
    bind(vec![Ctrl, Shift], ch("z"), MenuAction::Redo);
    bind(vec![Ctrl, Shift], ch("d"), MenuAction::Unsaved);
    bind(vec![Ctrl, Shift], ch("c"), MenuAction::CopyVcard);
    bind(vec![Ctrl, Shift], ch("e"), MenuAction::Export);
    bind(vec![Ctrl, Shift], ch("i"), MenuAction::Import);
    for kb in cosmic_keylabel::help_binds() {
        m.insert(kb, MenuAction::Shortcuts);
    }
    m
}

#[derive(Clone, Debug)]
pub enum Message {
    Eds(Vec<Event>),
    /// Whether each online account works.
    Accounts(Vec<eds_calendar::health::Account>),
    /// Close on the bar of the account with this UID.
    CloseSignIn(String),
    Photos(Vec<photos::Done>),
    Search(String),
    SearchClear,
    FocusSearch,
    ScrollToFocus,
    ScrollCard(f32),
    Nav(Nav),
    Select(ContactId),
    Scrolled(Viewport),
    Letter(Heading),
    Key {
        key: Key,
        physical: keyboard::key::Physical,
        modifiers: Modifiers,
        text: Option<String>,
        /// A widget took the key press.
        captured: bool,
    },
    Edit(EditMsg),
    Share(crate::share_app::ShareMsg),
    Import(crate::import_app::ImportMsg),
    Menu(MenuAction),
    ToggleSidebar,
    Back,
    Launch(Launch),
    Hover(Option<usize>),
    SearchEverywhere,
    OpenAccounts,
    /// Closes the "tool is not installed" dialog.
    CloseAccountsDialog,
    /// Puts the keyboard on the main button of the dialog that is up.
    FocusDialog,
    Retry,
    Handlers(Handlers),
    LoadingLabel,
    /// The pointer was used: the focus mark goes away.
    PointerUsed,
    /// No program could open a link.
    OpenFailed,
    /// Scrolls the list to where the state says it is.
    Rescroll,
    /// A `show` request waited long enough for its book.
    ShowTimeout,
    CloseToast(ToastId),
    CloseDrawer,
    SetSort(usize),
    SetNames(usize),
    SetMap(usize),
    SetDefaultBook(usize),
    ConfigChanged(Config),
    Surface(cosmic::surface::Action),
    /// A divider was pressed: a drag starts.
    DividerPress(Divider),
    /// The pointer is over a divider, or left it.
    DividerHover(Option<Divider>),
    /// The pointer moved to this x while a divider is dragged.
    DividerMove(f32),
    /// The button went up: the drag ends and the widths are saved.
    DividerRelease,
    /// A divider was double-clicked: its pane gets the default width.
    DividerReset(Divider),
    Show(ContactId),
    PerfStep,
    PerfIdleStart,
    PerfIdleEnd,
    None,
}

/// The labels of the settings drop-downs.
struct Choices {
    sort: Vec<String>,
    names: Vec<String>,
    map: Vec<String>,
}

pub struct App {
    core: Core,
    pub state: State,
    keybinds: HashMap<KeyBind, MenuAction>,
    pub(crate) menus: Menus,
    /// `keybinds` relabeled for the menus' shortcut text.
    menu_keys: HashMap<KeyBind, MenuAction>,
    /// What the context drawer shows while it is open.
    drawer: crate::help::Drawer,
    about: cosmic::widget::about::About,
    pub(crate) toasts: Toasts<Message>,
    pub(crate) undo_toasts: UndoToasts,
    pub(crate) ed: EditHost,
    pub(crate) import: Option<crate::import_app::Import>,
    cache: Cache<widget::image::Handle>,
    big: Option<(ContactId, u32, widget::image::Handle)>,
    /// The contact in the card pane, and whether the form is there: a change scrolls the pane to its top.
    card_shown: (Option<ContactId>, bool),
    loader: Loader,
    pub(crate) eds: eds::Handle,
    /// Runs for as long as the window does.
    _account_watch: eds_calendar::health::Watch,
    handlers: Handlers,
    hover: Option<usize>,
    pub scroll_id: widget::Id,
    pub card_scroll_id: widget::Id,
    pub search_id: widget::Id,
    show_loading_label: bool,
    /// The last input was a navigation key, so the active pane is marked.
    keyboard_focus: bool,
    accounts_installed: bool,
    /// The accounts tool was asked for and is not installed: the dialog with the install command is up.
    accounts_missing: bool,
    config_handle: Option<cosmic_config::Config>,
    /// The divider being dragged, with the pointer's x and the pane's width when the drag began.
    pub divider_drag: Option<DividerDrag>,
    pub divider_hover: Option<Divider>,
    choices: Choices,
    started: Instant,
    ready_logged: bool,
    full_logged: bool,
    search_seq: u64,
    select_seq: u64,
    typed_seq: u64,
    perf: Option<crate::perf::Script>,
    last_summary: String,
}

fn show_timeout() -> Task<Message> {
    cosmic::task::future(async {
        tokio::time::sleep(SHOW_WAIT).await;
        Message::ShowTimeout
    })
}

fn log(msg: &str) {
    eprintln!("{} app: {msg}", crate::clock());
}

impl App {
    fn scale(&self) -> f32 {
        self.core.scale_factor().max(1.0)
    }

    fn row_px(&self) -> u32 {
        (ROW_PHOTO * self.scale()).ceil() as u32
    }

    fn card_px(&self) -> u32 {
        (CARD_PHOTO * self.scale()).ceil() as u32
    }

    fn scroll_to(&self, y: f32) -> Task<Message> {
        cosmic::iced::widget::operation::scroll_to(
            self.scroll_id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )
    }

    pub(crate) fn scroll_task(&self, y: Option<f32>) -> Task<Message> {
        y.map_or_else(Task::none, |y| self.scroll_to(y))
    }

    /// Asks for the photos of the rows in and near the view.
    pub(crate) fn want_photos(&mut self) {
        let range = self
            .state
            .lines()
            .built(self.state.offset, self.state.view_h);
        let mut with_photo = Vec::new();
        for l in &self.state.lines().items()[range] {
            if let crate::list::Line::Contact(id) = l
                && self
                    .state
                    .directory()
                    .get(id)
                    .is_some_and(|e| e.contact().photo.is_some())
            {
                with_photo.push(id.clone());
            }
        }
        let px = self.row_px();
        let wants = self.cache.plan(with_photo.iter(), px);
        if wants.is_empty() {
            return;
        }
        let jobs = wants
            .into_iter()
            .filter_map(|w| {
                let src = Source::of(self.state.directory().get(&w.id)?.card())?;
                Some((w.id, src, w.px))
            })
            .collect();
        self.loader.want(jobs);
    }

    fn want_big(&mut self) {
        let Some(id) = self.state.selected().cloned() else {
            self.big = None;
            return;
        };
        let px = self.card_px();
        if self.big.as_ref().is_some_and(|b| b.0 == id && b.1 == px) {
            return;
        }
        self.big = None;
        if let Some(src) = self
            .state
            .directory()
            .get(&id)
            .and_then(|e| Source::of(e.card()))
        {
            self.loader.want_big(id, src, px);
        }
    }

    pub(crate) fn launch(&mut self, l: Launch) -> Task<Message> {
        match l {
            Launch::Open(uri) => cosmic::task::future(async move {
                match tokio::task::spawn_blocking(move || run_open(&uri)).await {
                    Ok(true) => Message::None,
                    _ => Message::OpenFailed,
                }
            }),
            Launch::Copy(text) => {
                let toast = self
                    .toasts
                    .push(Toast::new(fl!("copied")).duration(Duration::from_secs(2)))
                    .map(cosmic::Action::App);
                Task::batch([cosmic::iced::clipboard::write(text), toast])
            }
            Launch::Show(id) => {
                let Some(left) = self.leave_edit() else {
                    return Task::none();
                };
                let y = self.state.show(id);
                self.want_big();
                self.want_photos();
                Task::batch([left, self.scroll_task(y), show_timeout()])
            }
        }
    }

    /// Selects a just-saved contact once its book delivers it.
    pub(crate) fn await_saved(&mut self, id: ContactId) -> Task<Message> {
        self.state.await_show(id);
        self.want_big();
        show_timeout()
    }

    pub(crate) fn after_selection(&mut self) {
        self.select_seq += 1;
        probe::mark("select", &self.select_seq.to_string());
        self.want_big();
    }

    fn card_view(&self) -> Option<CardView> {
        let e = self.state.selected_entry()?;
        let book = self.state.book(&e.id().book);
        Some(card::build(
            e,
            &card::Ctx {
                dir: self.state.directory(),
                name_order: self.state.config.name_order,
                map: self.state.config.map,
                handlers: self.handlers,
                book_name: book.map(|b| b.book.name.clone()),
                read_only: book.is_some_and(|b| !b.book.writable),
            },
        ))
    }

    fn save<F: FnOnce(&mut Config, &cosmic_config::Config)>(&mut self, f: F) {
        if let Some(h) = &self.config_handle {
            let mut c = self.state.config.clone();
            f(&mut c, h);
        }
    }

    /// The widths the sidebar and the list have now, kept inside their limits for this window.
    pub fn pane_widths(&self) -> (f32, f32) {
        let c = &self.state.config;
        let mut sidebar = layout::saved_width(c.sidebar_w, layout::SIDEBAR_W);
        let mut list = layout::saved_width(c.list_w, layout::LIST_W);
        if let Some(drag) = &self.divider_drag {
            match drag.which {
                Divider::Sidebar => sidebar = drag.width,
                Divider::List => list = drag.width,
            }
        }
        layout::pane_widths(self.state.layout, self.state.width, sidebar, list)
    }

    fn store_width(&mut self, which: Divider, w: u32) {
        self.save(|c, h| {
            let _ = match which {
                Divider::Sidebar => c.set_sidebar_w(h, w),
                Divider::List => c.set_list_w(h, w),
            };
        });
        match which {
            Divider::Sidebar => self.state.config.sidebar_w = w,
            Divider::List => self.state.config.list_w = w,
        }
    }

    fn apply_config(&mut self, c: Config) -> Task<Message> {
        let sort_changed = self.state.config.sort != c.sort;
        self.state.config = c.clone();
        if sort_changed {
            let y = self.state.set_sort(c.sort.into());
            self.want_photos();
            return self.scroll_task(y);
        }
        Task::none()
    }

    fn on_eds(&mut self, events: Vec<Event>) -> Task<Message> {
        let n = events.len();
        let had_rows = self.state.list_view() == crate::state::ListView::Rows;
        let out = self.state.apply_events(events);
        if probe::enabled() {
            let sel = self
                .state
                .selected()
                .is_some_and(|s| out.touched.contains(s));
            probe::mark(
                "touched",
                &format!("n={} selected={sel}", out.touched.len()),
            );
        }
        for id in &out.touched {
            self.cache.invalidate(id);
        }
        if self
            .state
            .selected()
            .is_some_and(|s| out.touched.contains(s))
        {
            self.big = None;
        }
        self.want_big();
        self.want_photos();
        let verify = self.verify_ready(&out.touched, false);
        if probe::enabled()
            && !self.full_logged
            && std::env::var("CONTACTS_PROBE_EXPECT")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .is_some_and(|n| self.state.all_count() >= n)
        {
            self.full_logged = true;
            probe::mark("list-full", &self.state.all_count().to_string());
        }
        if !self.ready_logged && !self.state.loading() && self.state.all_count() > 0 {
            self.ready_logged = true;
            log(&format!(
                "list ready: {} contacts in {} ms",
                self.state.all_count(),
                self.started.elapsed().as_millis()
            ));
            probe::mark("list-ready", &self.state.all_count().to_string());
            if self.perf.is_some() {
                return Task::batch([
                    verify,
                    self.scroll_task(out.scroll),
                    cosmic::task::future(async {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        Message::PerfIdleStart
                    }),
                ]);
            }
        }
        log(&format!(
            "events {n}, contacts {}, rows {}",
            self.state.all_count(),
            self.state.lines().len()
        ));
        // The list widget does not exist until the first rows do, so a scroll asked for with them is repeated once
        // they are laid out.
        let rescroll = (out.scroll.is_some() && !had_rows).then(|| {
            cosmic::task::future(async {
                tokio::time::sleep(RESCROLL_AFTER).await;
                Message::Rescroll
            })
        });
        Task::batch(
            [verify, self.scroll_task(out.scroll)]
                .into_iter()
                .chain(rescroll),
        )
    }

    fn perf_step(&mut self) -> Task<Message> {
        let Some(mut script) = self.perf.take() else {
            return Task::none();
        };
        let step = script.step(&self.state, Instant::now());
        self.perf = Some(script);
        match step {
            crate::perf::Step::None => Task::none(),
            crate::perf::Step::Scroll(y) => {
                self.state.scrolled(y, self.state.view_h);
                self.want_photos();
                self.scroll_to(y)
            }
            crate::perf::Step::Search(q) => {
                self.search_seq += 1;
                probe::mark("search", &self.search_seq.to_string());
                let out = self.state.set_query(&q);
                self.want_big();
                self.want_photos();
                self.scroll_task(out.scroll)
            }
            crate::perf::Step::Select(id) => {
                let y = self.state.select(id, true);
                self.after_selection();
                self.scroll_task(y)
            }
            crate::perf::Step::OpenForm => self.begin_edit(),
            crate::perf::Step::Type(c) => {
                let Some(s) = self.ed.session.as_ref() else {
                    return Task::none();
                };
                let text = format!("{}{c}", s.edit.form.name.given);
                self.typed_seq += 1;
                probe::mark("typed", &self.typed_seq.to_string());
                self.on_edit(EditMsg::Op(crate::editor::Op::Text(
                    crate::editor::Text::Given,
                    text,
                )))
            }
            crate::perf::Step::Exit => crate::leave::leave(),
        }
    }
}

/// Hands a link to the desktop and waits for `xdg-open`, found on the PATH, to finish. `false` when it could not
/// start or reported a failure.
fn run_open(uri: &str) -> bool {
    match std::process::Command::new("xdg-open")
        .arg(uri)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) => {
            if !status.success() {
                log(&format!("xdg-open failed: {status}"));
            }
            status.success()
        }
        Err(e) => {
            log(&format!("could not start xdg-open: {:?}", e.kind()));
            false
        }
    }
}

/// Which of `tel:`, `sms:` and `geo:` an installed app handles.
fn detect_handlers() -> Handlers {
    let has = |scheme: &str| {
        std::process::Command::new("xdg-mime")
            .args(["query", "default", &format!("x-scheme-handler/{scheme}")])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| {
                o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty()
            })
    };
    Handlers {
        tel: has("tel"),
        sms: has("sms"),
        geo: has("geo"),
    }
}

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Cli;
    type Message = Message;
    const APP_ID: &'static str = crate::APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, flags: Cli) -> (Self, Task<Message>) {
        crate::fl::init();
        core.set_header_title(String::new());
        let config = Config::load();
        let mut state = State::new(config, DEFAULT_SIZE.0);
        state.view_h = DEFAULT_SIZE.1 - HEADER_H;
        let sink: eds::LogSink = std::sync::Arc::new(|l| eprintln!("{l}"));
        let eds = eds::start(eds::Config {
            log: sink,
            ..eds::Config::default()
        });
        *EVENTS.lock().expect("events lock") = Some(eds.events().clone());
        let account_watch = accounts::watch();
        let loader = Loader::start(3);
        let (menus, menu_actions) = Menus::new("contacts-menu");
        let mut app = App {
            core,
            state,
            keybinds: keybinds(),
            menus,
            menu_keys: crate::help::menu_keys(&keybinds()),
            drawer: crate::help::Drawer::Settings,
            about: crate::help::about(),
            toasts: Toasts::new(Message::CloseToast),
            undo_toasts: UndoToasts::default(),
            ed: EditHost::new(),
            import: None,
            cache: Cache::new(photos::CACHE_BUDGET),
            big: None,
            card_shown: (None, false),
            loader,
            eds,
            _account_watch: account_watch,
            handlers: Handlers::default(),
            hover: None,
            scroll_id: widget::Id::new("contact-list"),
            card_scroll_id: widget::Id::new("contact-card"),
            search_id: widget::Id::new("contact-search"),
            show_loading_label: false,
            keyboard_focus: false,
            accounts_installed: eds::online_accounts_installed(),
            accounts_missing: false,
            config_handle: settings::handle(),
            divider_drag: None,
            divider_hover: None,
            choices: Choices {
                sort: vec![fl!("sort-first"), fl!("sort-last")],
                names: vec![fl!("names-first"), fl!("names-last")],
                map: vec![fl!("map-auto"), fl!("map-osm"), fl!("map-geo")],
            },
            started: Instant::now(),
            ready_logged: false,
            full_logged: false,
            search_seq: 0,
            select_seq: 0,
            typed_seq: 0,
            perf: crate::perf::Script::from_env(),
            last_summary: String::new(),
        };
        app.core.set_keyboard_nav(true);
        let show_requested = flags.flags.show.is_some();
        if let Some(id) = flags.flags.show {
            app.state.show(id);
        }
        let handlers = cosmic::task::future(async {
            let h = tokio::task::spawn_blocking(detect_handlers)
                .await
                .unwrap_or_default();
            Message::Handlers(h)
        });
        let label = cosmic::task::future(async {
            tokio::time::sleep(LOADING_LABEL_AFTER).await;
            Message::LoadingLabel
        });
        log("started");
        let wait = if show_requested {
            show_timeout()
        } else {
            Task::none()
        };
        let dir = app.ed.dir.clone();
        let drafts = cosmic::task::future(async move {
            let listed = tokio::task::spawn_blocking(move || {
                let l = contacts_core::Drafts::new(dir).list();
                if !l.problems.is_empty() {
                    log(&format!(
                        "{} draft files could not be read",
                        l.problems.len()
                    ));
                }
                l.drafts
            })
            .await
            .unwrap_or_default();
            Message::Edit(EditMsg::DraftsListed(listed))
        });
        (
            app,
            Task::batch([menu_actions, handlers, label, wait, drafts]),
        )
    }

    fn on_window_resize(&mut self, _id: cosmic::iced::window::Id, width: f32, height: f32) {
        self.state.resize(width);
        self.state.view_h = (height - HEADER_H).max(100.0);
        self.want_photos();
    }

    fn on_context_drawer(&mut self) -> Task<Message> {
        Task::none()
    }

    /// The close button in the header: the window is not closed first, the process ends with it.
    fn on_app_exit(&mut self) -> Option<Message> {
        Some(Message::Edit(EditMsg::CloseWindow))
    }

    /// The compositor closed the window.
    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Message> {
        self.menus.closed(id);
        crate::edit_ops::closing_ends_app(id, self.main_window())
            .then_some(Message::Edit(EditMsg::CloseWindow))
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        view::dialog(self)
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        view::header_start(self)
    }

    fn header_center(&self) -> Vec<Element<'_, Message>> {
        view::header_center(self)
    }

    fn header_end(&self) -> Vec<Element<'_, Message>> {
        let mut v = view::header_end(self);
        if probe::enabled() {
            v.push(
                probe::Frame {
                    search: self.search_seq,
                    select: self.select_seq,
                    typed: self.typed_seq,
                }
                .into(),
            );
        }
        v
    }

    fn context_drawer(&self) -> Option<cosmic::app::context_drawer::ContextDrawer<'_, Message>> {
        if !self.core.window.show_context {
            return None;
        }
        Some(crate::help::drawer(self, self.drawer))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            event::listen_with(|e, status, _| match e {
                IcedEvent::Keyboard(keyboard::Event::KeyPressed {
                    key,
                    physical_key,
                    modifiers,
                    text,
                    ..
                }) => {
                    // A character a text field took is not ours.
                    let typed_text = status == event::Status::Captured
                        && !modifiers.control()
                        && !matches!(key, Key::Named(_));
                    // Home and End a text field took moved its cursor and nothing else.
                    let cursor_key = status == event::Status::Captured
                        && matches!(key, Key::Named(Named::Home | Named::End));
                    (!typed_text && !cursor_key).then(|| Message::Key {
                        key,
                        physical: physical_key,
                        modifiers,
                        text: text.map(|t| t.to_string()),
                        captured: status == event::Status::Captured,
                    })
                }
                IcedEvent::Mouse(cosmic::iced::mouse::Event::ButtonPressed(_)) => {
                    Some(Message::PointerUsed)
                }
                _ => None,
            }),
            Subscription::run_with(2u8, |_| {
                let rx = EVENTS
                    .lock()
                    .expect("events lock")
                    .take()
                    .expect("the EDS receiver is set before the first subscription");
                // Events that arrive close together are applied together: the list is rebuilt once for the lot.
                futures::stream::unfold(rx, |rx| async move {
                    let first = rx.recv().await.ok()?;
                    let mut batch = vec![first];
                    let end = Instant::now() + EVENT_WINDOW_MAX;
                    while let Some(left) = end.checked_duration_since(Instant::now()) {
                        match tokio::time::timeout(left.min(EVENT_QUIET), rx.recv()).await {
                            Ok(Ok(ev)) => batch.push(ev),
                            _ => break,
                        }
                    }
                    Some((Message::Eds(batch), rx))
                })
            }),
            accounts::reports(),
            photos::results().map(Message::Photos),
            self.core
                .watch_config::<Config>(crate::APP_ID)
                .map(|u| Message::ConfigChanged(u.config)),
        ];
        if self.divider_drag.is_some() {
            subs.push(event::listen_with(|e, _, _| match e {
                IcedEvent::Mouse(cosmic::iced::mouse::Event::CursorMoved { position }) => {
                    Some(Message::DividerMove(position.x))
                }
                IcedEvent::Mouse(cosmic::iced::mouse::Event::ButtonReleased(_)) => {
                    Some(Message::DividerRelease)
                }
                _ => None,
            }));
        }
        if self.ed.waiting() {
            subs.push(
                cosmic::iced::time::every(Duration::from_secs(15))
                    .map(|_| Message::Edit(EditMsg::VerifyTick)),
            );
        }
        if !self.ed.deletes.is_empty() {
            subs.push(
                cosmic::iced::time::every(Duration::from_millis(500))
                    .map(|_| Message::Edit(EditMsg::DeleteTick)),
            );
        }
        if self.perf.as_ref().is_some_and(|p| p.ticking()) {
            subs.push(
                cosmic::iced::time::every(Duration::from_millis(8)).map(|_| Message::PerfStep),
            );
        }
        Subscription::batch(subs)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.update_inner(message);
        self.retire_toasts();
        let owed = self.state.take_owed_scroll();
        // Each contact's card, and the form, starts at its top: the two share one scrollable.
        let shown = (self.state.selected().cloned(), self.ed.session.is_some());
        let top = (shown != self.card_shown).then(|| {
            self.card_shown = shown;
            self.hover = None;
            cosmic::iced::widget::operation::scroll_to(
                self.card_scroll_id.clone(),
                AbsoluteOffset {
                    x: None,
                    y: Some(0.0),
                },
            )
        });
        self.mark_state();
        Task::batch([task, self.scroll_task(owed)].into_iter().chain(top))
    }

    fn dbus_activation(&mut self, msg: cosmic::dbus_activation::Message) -> Task<Message> {
        if let cosmic::dbus_activation::Details::ActivateAction { action, args } = msg.msg
            && action == "show"
            && args.len() == 2
        {
            log("show request from a second start");
            probe::mark("show-request", "");
            let task = self.launch(Launch::Show(ContactId::new(&args[0], &args[1])));
            self.mark_state();
            return task;
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let content = view::content(self);
        widget::toaster(&self.toasts, content)
    }
}

impl App {
    fn retire_toasts(&mut self) {
        let (ed, now) = (&self.ed, Instant::now());
        self.undo_toasts
            .retire(&mut self.toasts, |about| match about {
                About::Delete(id) => ed.deletes.hides(id),
                About::Form(n) => ed.can_take_back(*n, now),
            });
    }

    pub(crate) fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Eds(events) => return self.on_eds(events),
            Message::Photos(done) => {
                for d in done {
                    if d.big {
                        if let (Some(h), true) = (d.handle, self.state.selected() == Some(&d.id)) {
                            self.big = Some((d.id, d.px, h));
                        }
                    } else {
                        let picture = d.handle.map(|h| (h, d.bytes));
                        self.cache.store(d.id, d.px, picture);
                    }
                }
            }
            Message::Search(q) => {
                self.search_seq += 1;
                probe::mark("search", &self.search_seq.to_string());
                let out = self.state.set_query(&q);
                self.want_big();
                self.want_photos();
                return self.scroll_task(out.scroll);
            }
            Message::ScrollToFocus => {
                let op = crate::focus::FocusInView::new(self.card_scroll_id.clone());
                return cosmic::iced::runtime::task::widget(op).map(|dy| {
                    // The end-to-end script types only after Tab has moved the focus.
                    probe::mark("tab", "");
                    match dy {
                        Some(dy) => cosmic::Action::App(Message::ScrollCard(dy)),
                        None => cosmic::Action::App(Message::None),
                    }
                });
            }
            Message::ScrollCard(dy) => {
                return cosmic::iced::widget::operation::scroll_by(
                    self.card_scroll_id.clone(),
                    AbsoluteOffset { x: 0.0, y: dy },
                );
            }
            Message::FocusSearch => return widget::text_input::focus(self.search_id.clone()),
            Message::SearchClear => {
                let out = self.state.set_query("");
                self.want_photos();
                return self.scroll_task(out.scroll);
            }
            Message::Nav(n) => {
                let y = self.state.set_nav(n);
                self.want_big();
                self.want_photos();
                return self.scroll_task(Some(y.unwrap_or(0.0)));
            }
            Message::Edit(m) => return self.on_edit(m),
            Message::Share(m) => return self.share_msg(m),
            Message::Import(m) => return self.import_msg(m),
            Message::Select(id) => {
                let Some(left) = self.leave_edit() else {
                    return Task::none();
                };
                let y = self.state.select(id, true);
                self.state.zone = Zone::List;
                self.after_selection();
                return Task::batch([left, self.scroll_task(y)]);
            }
            Message::Scrolled(v) => {
                self.state
                    .scrolled(v.absolute_offset().y, v.bounds().height);
                self.want_photos();
            }
            Message::Letter(h) => {
                let y = self.state.jump_to_heading(h);
                self.want_photos();
                return self.scroll_task(y);
            }
            Message::Key {
                key,
                physical,
                modifiers,
                text,
                captured,
            } => {
                if matches!(key, Key::Named(Named::Escape)) {
                    return self.escape(captured);
                }
                let top = self.top_layer();
                if top.is_dialog() {
                    let ends = !matches!(top, Top::Import)
                        && self.keybinds.iter().any(|(kb, a)| {
                            matches!(a, MenuAction::CloseWindow | MenuAction::Quit)
                                && kb.matches(modifiers, &key, Some(&physical))
                        });
                    if ends {
                        return self.on_edit(EditMsg::CloseWindow);
                    }
                    return self.dialog_key(top, &key, captured);
                }
                let editing = self.ed.session.is_some();
                if matches!(key, Key::Named(Named::Enter))
                    && !captured
                    && !editing
                    && modifiers.is_empty()
                    && self.state.active_zone() == Zone::Card
                {
                    return self.on_edit(EditMsg::EnterOnCard);
                }
                self.keyboard_focus |= matches!(
                    key,
                    Key::Named(
                        Named::Tab
                            | Named::F6
                            | Named::ArrowUp
                            | Named::ArrowDown
                            | Named::PageUp
                            | Named::PageDown
                            | Named::Home
                            | Named::End
                    )
                );
                if matches!(key, Key::Named(Named::Tab)) {
                    // Focus moves after this event is handled; look where it went a moment later.
                    return Task::future(async {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        cosmic::Action::App(Message::ScrollToFocus)
                    });
                }
                if let Some(a) = self
                    .keybinds
                    .iter()
                    .find(|(kb, _)| kb.matches(modifiers, &key, Some(&physical)))
                    .map(|(_, a)| *a)
                {
                    // While a form is open its text boxes own the keys that move through the list, and a
                    // widget that took Delete or Ctrl+Z wanted it for its text.
                    let for_form = matches!(
                        a,
                        MenuAction::Save
                            | MenuAction::Settings
                            | MenuAction::Shortcuts
                            | MenuAction::CloseWindow
                            | MenuAction::Quit
                    );
                    let wanted_by_widget = captured
                        && matches!(a, MenuAction::Delete | MenuAction::Undo | MenuAction::Redo);
                    if (editing && !for_form) || wanted_by_widget {
                        return Task::none();
                    }
                    return self.update(Message::Menu(a));
                }
                if editing {
                    return Task::none();
                }
                if let Some(t) = text
                    && !modifiers.control()
                    && !modifiers.alt()
                    && !modifiers.logo()
                    && t.chars().all(|c| !c.is_control())
                    && !t.is_empty()
                    && self.state.zone != Zone::Sidebar
                {
                    let now = self.started.elapsed();
                    let y = self.state.type_char(&t, now);
                    self.want_photos();
                    self.after_selection();
                    return self.scroll_task(y);
                }
            }
            Message::Menu(a) => return self.on_menu(a),
            Message::ToggleSidebar => {
                self.state.toggle_sidebar();
            }
            Message::Back => {
                if self.ed.session.is_some() {
                    return self.on_edit(EditMsg::Cancel);
                }
                self.state.pane = Pane::List;
                self.state.zone = Zone::List;
            }
            Message::Launch(l) => return self.launch(l),
            Message::Hover(h) => self.hover = h,
            Message::SearchEverywhere => {
                let y = self.state.search_everywhere();
                self.want_photos();
                return self.scroll_task(Some(y.unwrap_or(0.0)));
            }
            Message::OpenAccounts => {
                if let Err(e) = eds::open_online_accounts() {
                    log(&format!("could not start Online Accounts: {:?}", e.kind()));
                    self.accounts_missing = true;
                    self.ed.menu = None;
                    return crate::layers::focus_primary();
                }
            }
            Message::CloseAccountsDialog => self.accounts_missing = false,
            Message::FocusDialog => {
                return widget::button::focus(crate::layers::DIALOG_PRIMARY.clone());
            }
            Message::Accounts(list) => {
                if self.state.set_accounts(list) {
                    log("an account works again");
                    self.eds.refresh();
                }
            }
            Message::CloseSignIn(uid) => self.state.close_sign_in(&uid),
            Message::Retry => self.eds.retry(),
            Message::Handlers(h) => self.handlers = h,
            Message::LoadingLabel => self.show_loading_label = true,
            Message::PointerUsed => self.keyboard_focus = false,
            Message::OpenFailed => {
                return self
                    .toasts
                    .push(Toast::new(fl!("open-failed")).duration(Duration::from_secs(4)))
                    .map(cosmic::Action::App);
            }
            Message::Rescroll => return self.scroll_to(self.state.offset),
            Message::ShowTimeout => {
                self.state.give_up_show();
            }
            Message::CloseToast(id) => self.toasts.remove(id),
            Message::CloseDrawer => self.core.set_show_context(false),
            Message::SetSort(i) => {
                let v = if i == 1 { SortBy::Last } else { SortBy::First };
                self.save(|c, h| {
                    let _ = c.set_sort(h, v);
                });
                let mut c = self.state.config.clone();
                c.sort = v;
                return self.apply_config(c);
            }
            Message::SetNames(i) => {
                let v = if i == 1 {
                    NameOrder::LastFirst
                } else {
                    NameOrder::FirstLast
                };
                self.save(|c, h| {
                    let _ = c.set_name_order(h, v);
                });
                self.state.config.name_order = v;
            }
            Message::SetMap(i) => {
                let v = match i {
                    1 => crate::actions::MapChoice::OpenStreetMap,
                    2 => crate::actions::MapChoice::GeoApp,
                    _ => crate::actions::MapChoice::Automatic,
                };
                self.save(|c, h| {
                    let _ = c.set_map(h, v);
                });
                self.state.config.map = v;
            }
            Message::SetDefaultBook(i) => {
                let uid = self.writable_books().1.get(i).cloned().unwrap_or_default();
                self.save(|c, h| {
                    let _ = c.set_default_book(h, uid.clone());
                });
                self.state.config.default_book = uid;
            }
            Message::DividerPress(d) => {
                let (sidebar, list) = self.pane_widths();
                let start_w = if d == Divider::Sidebar { sidebar } else { list };
                self.divider_drag = Some(DividerDrag {
                    which: d,
                    start_x: None,
                    start_w,
                    width: start_w,
                });
            }
            Message::DividerHover(d) => self.divider_hover = d,
            Message::DividerMove(x) => {
                if let Some(drag) = &mut self.divider_drag {
                    let start_x = *drag.start_x.get_or_insert(x);
                    drag.width = drag.start_w + x - start_x;
                }
            }
            Message::DividerRelease => {
                // Keep what the limits left, not what the pointer asked for. Only the dragged width is saved:
                // the other keeps what the user chose, even when this window is too small for it.
                let (sidebar, list) = self.pane_widths();
                if let Some(drag) = self.divider_drag.take() {
                    let w = if drag.which == Divider::Sidebar {
                        sidebar
                    } else {
                        list
                    };
                    self.store_width(drag.which, w.round() as u32);
                }
            }
            Message::DividerReset(d) => {
                self.divider_drag = None;
                let default = match d {
                    Divider::Sidebar => layout::SIDEBAR_W,
                    Divider::List => layout::LIST_W,
                };
                self.store_width(d, default.round() as u32);
            }
            Message::ConfigChanged(c) => return self.apply_config(c),
            Message::Surface(a) => self.menus.send(a),
            Message::Show(id) => return self.launch(Launch::Show(id)),
            Message::PerfStep => return self.perf_step(),
            Message::PerfIdleStart => {
                probe::mark(
                    "idle-start",
                    &format!("cpu={} rss_kb={}", probe::process_cpu_us(), probe::rss_kb()),
                );
                return cosmic::task::future(async {
                    tokio::time::sleep(Duration::from_secs(8)).await;
                    Message::PerfIdleEnd
                });
            }
            Message::PerfIdleEnd => {
                probe::mark(
                    "idle-end",
                    &format!("cpu={} rss_kb={}", probe::process_cpu_us(), probe::rss_kb()),
                );
                if let Some(p) = &mut self.perf {
                    p.start_ticks(&self.state);
                }
            }
            Message::None => {}
        }
        Task::none()
    }
}

impl App {
    /// Writes the state line when it changed; the end-to-end script reads it.
    fn mark_state(&mut self) {
        if probe::enabled() {
            let (sidebar_w, list_w) = self.pane_widths();
            let summary = format!(
                "{} {} {} sidebar_w={sidebar_w} list_w={list_w} dragging={} accounts_dialog={} top={:?}",
                self.state.summary(),
                self.edit_summary(),
                self.import_summary(),
                self.divider_drag.is_some(),
                self.accounts_missing,
                self.top_layer()
            );
            if summary != self.last_summary {
                probe::mark("state", &summary);
                self.last_summary = summary;
            }
        }
    }

    pub(crate) fn set_drawer_shown(&mut self, shown: bool) {
        self.core.set_show_context(shown);
    }

    /// Escape with nothing open: clears the search or goes back a pane.
    pub(crate) fn escape_window(&mut self) -> Task<Message> {
        match self.state.escape() {
            Some(out) => {
                self.want_photos();
                self.want_big();
                self.scroll_task(out.scroll)
            }
            None => Task::none(),
        }
    }

    /// A key that scrolls the card while its pane is the active one.
    fn move_card(&mut self, a: MenuAction) -> Task<Message> {
        use crate::focus::{CardKey, CardMove, card_move};
        let key = match a {
            MenuAction::Previous => CardKey::Up,
            MenuAction::Next => CardKey::Down,
            MenuAction::PageUp => CardKey::PageUp,
            MenuAction::PageDown => CardKey::PageDown,
            MenuAction::First => CardKey::Home,
            _ => CardKey::End,
        };
        let id = self.card_scroll_id.clone();
        match card_move(key, self.state.view_h) {
            CardMove::By(y) => {
                cosmic::iced::widget::operation::scroll_by(id, AbsoluteOffset { x: 0.0, y })
            }
            CardMove::To(y) => cosmic::iced::widget::operation::scroll_to(
                id,
                AbsoluteOffset {
                    x: None,
                    y: Some(y),
                },
            ),
        }
    }

    fn on_menu(&mut self, a: MenuAction) -> Task<Message> {
        let move_list = |app: &mut App, f: &dyn Fn(&mut State) -> Option<f32>| {
            let y = f(&mut app.state);
            app.want_photos();
            app.after_selection();
            app.scroll_task(y)
        };
        match a {
            MenuAction::Find => {
                if self.state.layout == Layout::Narrow && self.state.pane == Pane::Card {
                    // The field lives on the list, which has to be drawn before it can take focus.
                    self.state.pane = Pane::List;
                    self.state.zone = Zone::List;
                    return Task::future(async {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        cosmic::Action::App(Message::FocusSearch)
                    });
                }
                widget::text_input::focus(self.search_id.clone())
            }
            MenuAction::ToggleSidebar => {
                self.state.toggle_sidebar();
                Task::none()
            }
            MenuAction::NextPane => {
                self.state.next_pane();
                Task::none()
            }
            MenuAction::PageUp | MenuAction::PageDown if self.state.active_zone() != Zone::Card => {
                Task::none()
            }
            MenuAction::Previous
            | MenuAction::Next
            | MenuAction::First
            | MenuAction::Last
            | MenuAction::PageUp
            | MenuAction::PageDown => {
                if self.state.active_zone() == Zone::Card {
                    return self.move_card(a);
                }
                let dir = if matches!(a, MenuAction::Previous | MenuAction::First) {
                    -1
                } else {
                    1
                };
                match self.state.zone {
                    Zone::Sidebar => {
                        let y = self.state.step_nav(dir);
                        self.want_photos();
                        self.scroll_task(Some(y.unwrap_or(0.0)))
                    }
                    Zone::Card => Task::none(),
                    Zone::List => match a {
                        MenuAction::First => move_list(self, &|s| s.select_edge(false)),
                        MenuAction::Last => move_list(self, &|s| s.select_edge(true)),
                        _ => move_list(self, &|s| s.step(dir)),
                    },
                }
            }
            MenuAction::Settings => self.toggle_drawer(crate::help::Drawer::Settings),
            MenuAction::Shortcuts => self.toggle_drawer(crate::help::Drawer::Shortcuts),
            MenuAction::About => self.toggle_drawer(crate::help::Drawer::About),
            MenuAction::CloseWindow | MenuAction::Quit => self.on_edit(EditMsg::CloseWindow),
            MenuAction::Edit => self.on_edit(EditMsg::Begin),
            MenuAction::NewContact => self.on_edit(EditMsg::New),
            MenuAction::Save => self.on_edit(EditMsg::Done),
            MenuAction::Delete => self.on_edit(EditMsg::Delete),
            MenuAction::Undo => self.on_edit(EditMsg::Undo),
            MenuAction::Redo => self.on_edit(EditMsg::Redo),
            MenuAction::Unsaved => self.on_edit(EditMsg::Reopen(None)),
            MenuAction::CopyVcard => self.copy_vcard(),
            MenuAction::Export => self.export_vcard(),
            MenuAction::Import => self.choose_import(),
            MenuAction::Accounts => self.update(Message::OpenAccounts),
        }
    }

    /// Opens the drawer on `which`, or closes it when it already shows that.
    fn toggle_drawer(&mut self, which: crate::help::Drawer) -> Task<Message> {
        let show = !(self.core.window.show_context && self.drawer == which);
        self.drawer = which;
        self.core.set_show_context(show);
        Task::none()
    }

    // Read access for the views.
    pub fn about_ref(&self) -> &cosmic::widget::about::About {
        &self.about
    }
    pub fn handlers(&self) -> Handlers {
        self.handlers
    }
    pub fn core_ref(&self) -> &Core {
        &self.core
    }
    pub fn photo(&self, id: &ContactId) -> Option<&widget::image::Handle> {
        self.cache.get(id)
    }
    pub fn big_photo(&self, id: &ContactId) -> Option<&widget::image::Handle> {
        self.big.as_ref().filter(|b| &b.0 == id).map(|b| &b.2)
    }
    pub fn hovered(&self) -> Option<usize> {
        self.hover
    }
    /// The pane to mark as the active one; `None` when the last input was the pointer.
    pub fn marked_zone(&self) -> Option<Zone> {
        self.keyboard_focus.then(|| self.state.active_zone())
    }
    pub fn loading_label(&self) -> bool {
        self.show_loading_label && self.state.loading()
    }
    pub fn accounts_missing(&self) -> bool {
        self.accounts_missing
    }
    pub fn accounts_installed(&self) -> bool {
        self.accounts_installed
    }
    pub fn keybinds_ref(&self) -> &HashMap<KeyBind, MenuAction> {
        &self.menu_keys
    }
    pub fn choices(&self) -> (&[String], &[String], &[String]) {
        (&self.choices.sort, &self.choices.names, &self.choices.map)
    }
    pub fn card(&self) -> Option<CardView> {
        self.card_view()
    }
    pub fn kind_of(&self, id: &ContactId) -> Option<Kind> {
        self.state.directory().get(id).map(|e| e.contact().kind)
    }
    pub(crate) fn main_window(&self) -> Option<cosmic::iced::window::Id> {
        self.core.main_window_id()
    }
    pub fn seqs(&self) -> (u64, u64) {
        (self.search_seq, self.select_seq)
    }
}

/// A divider drag in progress.
#[derive(Clone, Copy, Debug)]
pub struct DividerDrag {
    pub which: Divider,
    /// The pointer's x at the first move; the drag measures from there.
    pub start_x: Option<f32>,
    pub start_w: f32,
    /// The width the pointer asks for now, before the limits are applied.
    pub width: f32,
}
