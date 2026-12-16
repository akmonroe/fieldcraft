//! The app on Android: the start (folders, log, crash reports, graphics), the eframe app around
//! `ModelApp`, and what the platform asks of it: the documents the pickers answer with, the
//! on-screen keyboard, the screen insets, the Back key, the clipboard, and the app going into the
//! background, where Android may end it without asking.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

type PickerFuture = Pin<Box<dyn Future<Output = Option<String>> + 'static>>;

use eframe::wgpu;
use fieldcraft_engine::Session;
use fieldcraft_ui_egui::ModelApp;
use fieldcraft_ui_egui::files::{FilePicker, Filter, PickFile, Services};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::window_chrome;
use winit::platform::android::activity::AndroidApp;

#[cfg(feature = "assistant")]
use craft_android::assistant;
use craft_android::documents::{self, Answers, Links, Outgoing, Purpose, Stamp, State};
use craft_android::graphics;
use craft_android::insets::Insets;
use craft_android::keyboard::{self, Typed, Visibility};
use craft_android::resume;

use crate::java;
use crate::logcat;
use crate::pointers::Pointers;
use crate::tls_keys;

/// The interface scale a phone-sized window starts with: body text of 12 points reads at about 14 dp.
const PHONE_SCALE: f32 = 1.15;

/// The scene's depth and stencil bits (a float depth where the device has it), as the desktop's.
const DEPTH_BITS: u8 = 24;
const FLOAT_DEPTH_BITS: u8 = 32;
const STENCIL_BITS: u8 = 8;

/// Where the app keeps its files. The Activity sets `HOME` (the app's private folder) and
/// `TMPDIR` (its cache) before the library starts, and the engine finds its own folders from
/// them (`XDG_*`).
#[derive(Clone, Debug)]
struct Folders {
    private: PathBuf,
    cache: PathBuf,
}

impl Folders {
    fn find(app: &AndroidApp) -> Folders {
        let env = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let private = env("HOME").or_else(|| app.internal_data_path()).unwrap_or_else(std::env::temp_dir);
        let cache = env("TMPDIR").unwrap_or_else(|| private.join("cache"));
        Folders { private, cache }
    }
    /// eframe's settings (`app.ron`) and `graphics.json`.
    fn settings(&self) -> PathBuf {
        self.private.join(".config").join("fieldcraft")
    }
    /// The working copies of designs linked to their documents, and the links.
    fn linked(&self) -> PathBuf {
        self.private.join("documents")
    }
    /// Copies of other documents opened to read (a STEP file, a mesh). Kept: what an import
    /// writes beside its file (a STEP's parts saved as separate files) lives there too.
    fn inbox(&self) -> PathBuf {
        self.private.join("imports")
    }
    /// Exports on their way to their documents.
    fn outbox(&self) -> PathBuf {
        self.cache.join("outbox")
    }
}

/// The wgpu backends for an API a start tries ([`graphics::Record::tried`]).
fn backends(tried: &str) -> wgpu::Backends {
    match tried {
        "gl" => wgpu::Backends::GL,
        "vulkan" => wgpu::Backends::VULKAN,
        _ => wgpu::Backends::VULKAN | wgpu::Backends::GL,
    }
}

/// The window's graphics setup: wgpu on `backends`, the device the viewport asks for
/// (`window_device_request`).
fn wgpu_options(backends: wgpu::Backends) -> eframe::egui_wgpu::WgpuConfiguration {
    let mut options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        setup.instance_descriptor.backends = backends;
        setup.power_preference = wgpu::PowerPreference::HighPerformance;
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| solidcraft_viewport_gpu::window_device_request(adapter, base(adapter)));
    }
    options
}

/// Run the app until the Activity is destroyed.
pub fn run(app: AndroidApp) {
    let folders = Folders::find(&app);
    let log_dir = fieldcraft_io::recovery::data_dir().map(|dir| dir.join("logs"));
    if log::set_boxed_logger(Box::new(logcat::Logcat)).is_ok() {
        let max = if std::env::var_os("FIELDCRAFT_INPUT_TRACE").is_some() || std::env::var_os("FIELDCRAFT_ANDROID_INPUT_DEBUG").is_some() {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        };
        log::set_max_level(max);
    } else if let Some(dir) = log_dir.as_deref() {
        let _ = std::fs::create_dir_all(dir);
        let _ = fieldcraft_engine::logfile::install(dir, log::LevelFilter::Info);
    }
    log::info!(
        "FieldCraft {} ({}) started on Android (API {}), files in {}",
        fieldcraft_update::VERSION,
        env!("FIELDCRAFT_SHORT_COMMIT"),
        AndroidApp::sdk_version(),
        folders.private.display()
    );
    solidcraft_ui_kit::set_clipboard_reader(java::clipboard);
    fieldcraft_ui_egui::theme::install_look();
    solidcraft_look::install_tables();
    let crashed = fieldcraft_engine::crash::default_dir()
        .map(|dir| fieldcraft_engine::crash::install(dir, fieldcraft_engine::crash::Build::current()))
        .unwrap_or_default();
    logcat::install_panic_hook();
    let settings = folders.settings();
    let start = graphics::start(&settings);
    fieldcraft_engine::crash::phase("window");
    let options = eframe::NativeOptions {
        android_app: Some(app.clone()),
        persistence_path: Some(settings.join("app.ron")),
        // The viewport paints in egui's wgpu pass; it needs the same depth attachment as
        // `fc_tris` (`Depth24Plus`). MSAA stays at one sample on Android.
        depth_buffer: DEPTH_BITS,
        stencil_buffer: STENCIL_BITS,
        multisampling: 1,
        wgpu_options: wgpu_options(backends(&start.record.tried)),
        #[cfg(feature = "assistant")]
        // Assistant tool waits + HTTP rounds wake a logic pass even after Suspended drops the window.
        event_loop_ready: Some(Box::new(|proxy| {
            let proxy = proxy.clone();
            assistant::set_logic_wake(move || {
                let _ = proxy.send_event(eframe::UserEvent::RunLogicNow { viewport_id: egui::ViewportId::ROOT });
            });
            assistant::set_away_hook(fieldcraft_ui_egui::agent_chat::set_background_capture_skip);
            fieldcraft_ui_egui::agent_chat::set_extra_wake(assistant::wake_logic);
        })),
        ..Default::default()
    };
    let tried = start.record.tried.clone();
    let result = eframe::run_native(
        "FieldCraft",
        options,
        Box::new(move |cc| Shell::new(cc, app, folders, crashed, start).map(|shell| Box::new(shell) as Box<dyn eframe::App>)),
    );
    if let Err(e) = result {
        log::error!("FieldCraft could not start on {tried}: {e}");
    }
    fieldcraft_engine::crash::end_session();
}

/// A copy between a document and a file, running on a worker.
enum Copied {
    /// A picked document copied in, for picker request `request` (`None`: opened from another app).
    In { request: Option<u32>, path: PathBuf, uri: String, name: String, link: bool, result: Result<(), String> },
    /// A linked design's save copied out, at this stamp of its file.
    Saved { path: String, name: String, stamp: Stamp, result: Result<(), String> },
    /// An export copied to its document.
    Exported { path: PathBuf, name: String, result: Result<(), String> },
    /// A new document created in the remembered folder.
    Created { request: u32, name: String, uri: Option<String> },
}

/// What the status line says about a document.
enum Notice {
    /// An export reached its document.
    Saved { name: String },
    /// A copy is running (a slow provider such as Drive).
    Copying { name: String },
    /// A document could not be copied in.
    Unreadable { name: String, reason: String },
    /// A linked design was saved in the app, but its document was not updated.
    NotWritten { name: String, reason: String },
    /// An export could not be copied to its document.
    ExportFailed { name: String, reason: String },
    /// A folder for a document's copy could not be made.
    Failed { name: String, reason: String },
}

impl Notice {
    fn show(self, app: &mut ModelApp) {
        let (text, error) = match self {
            Notice::Saved { name } => (format!("Saved to {name}"), false),
            Notice::Copying { name } => (format!("Copying {name}…"), false),
            Notice::Unreadable { name, reason } => (format!("Could not read {name}: {reason}"), true),
            Notice::NotWritten { name, reason } => (format!("Could not update {name}: {reason}"), true),
            Notice::ExportFailed { name, reason } | Notice::Failed { name, reason } => (format!("Could not write {name}: {reason}"), true),
        };
        app.set_status(text, error);
    }
}

/// The documents side of the app: the pickers waiting for answers, the designs linked to their
/// documents, the exports on their way out and the copies running. Shared with the picker
/// services in `ModelApp::services`.
struct Documents {
    folders: Folders,
    answers: Answers,
    links: Links,
    outgoing: Vec<Outgoing>,
    /// Paths being copied now (a save is not copied out twice at once).
    copying: Vec<PathBuf>,
    /// The folder picker waiting for its answer.
    folder_request: Option<u32>,
    /// Names being copied, for the progress line.
    copying_names: Vec<String>,
    done_tx: mpsc::Sender<Copied>,
    done_rx: mpsc::Receiver<Copied>,
    ctx: egui::Context,
    /// When the links and exports were last looked at.
    checked: Instant,
}

/// The design files the app links to their documents: a design saved again writes its document.
const MODEL_EXTENSIONS: [&str; 4] = ["fc", "fieldcraft", "inp", "json"];

fn is_model_file(name: &str) -> bool {
    documents::extension(name).is_some_and(|e| MODEL_EXTENSIONS.contains(&e.as_str()))
}

/// How often the links and exports are looked at (a stat of each file).
const CHECK_EVERY: Duration = Duration::from_millis(400);

impl Documents {
    fn new(folders: Folders, ctx: &egui::Context) -> Documents {
        let (done_tx, done_rx) = mpsc::channel();
        let mut links = Links::load(&folders.linked().join("links.json"));
        links.prune();
        // Exports are only ever on their way to their documents: those an earlier run left are
        // gone with it.
        let _ = std::fs::remove_dir_all(folders.outbox());
        Documents {
            folders,
            answers: Answers::default(),
            links,
            outgoing: Vec::new(),
            copying: Vec::new(),
            folder_request: None,
            copying_names: Vec::new(),
            done_tx,
            done_rx,
            ctx: ctx.clone(),
            checked: Instant::now(),
        }
    }

    fn save_links(&self) {
        if let Err(e) = self.links.save(&self.folders.linked().join("links.json")) {
            log::warn!("documents: the links were not saved: {e}");
        }
    }

    /// Open's picker: the document is copied in, and the copy opened.
    fn pick_open(&mut self, filters: &[Filter]) -> PickerFuture {
        let extensions: Vec<String> = filters.iter().flat_map(|f| f.extensions.iter().cloned()).collect();
        let (request, answer) = self.answers.ask(Purpose::Open { extensions });
        // Providers type CAD files as they like (most as application/octet-stream), so the
        // picker offers every document and the engine reads the format from the name.
        java::pick_open(request, &[]);
        Box::pin(answer)
    }

    /// A folder to remember: later saves of new files go there without another picker.
    fn pick_folder(&mut self) -> PickerFuture {
        let (request, answer) = self.answers.ask(Purpose::Folder);
        self.folder_request = Some(request);
        java::pick_tree();
        Box::pin(answer)
    }

    /// The tree picker answered.
    fn folder_picked(&mut self, uri: Option<String>) {
        let Some(request) = self.folder_request.take() else { return };
        self.answers.answer(request, uri);
    }

    /// Save As's and an export's picker: the engine writes a file of the app's, which goes to
    /// the document picked.
    fn pick_save(&mut self, name: &str, extensions: &[&str]) -> PickerFuture {
        let design = extensions.iter().any(|e| MODEL_EXTENSIONS.contains(e));
        let ext = documents::extension(name).or_else(|| extensions.first().map(|e| e.to_string())).unwrap_or_default();
        let name = documents::safe_name(name, Some(&ext));
        let (request, answer) = self.answers.ask(if design { Purpose::SaveDesign } else { Purpose::Export });
        // A remembered folder takes the new file directly, so Save can go to the shared folder.
        // Creating it talks to the provider, so it runs off the window thread.
        if !java::default_folder().is_empty() {
            let done = self.done_tx.clone();
            let ctx = self.ctx.clone();
            let mime = documents::mime_for(&name).to_string();
            let shown = name.clone();
            let spawned = std::thread::Builder::new().name("document create".into()).spawn(move || {
                let uri = java::create_in_folder(&shown, &mime);
                let _ = done.send(Copied::Created { request, name: shown, uri });
                ctx.request_repaint();
            });
            if spawned.is_ok() {
                return Box::pin(answer);
            }
        }
        java::pick_save(request, &name, documents::mime_for(&name));
        Box::pin(answer)
    }

    /// A picker answered (`uri`: `None` when cancelled).
    fn picked(&mut self, request: u32, uri: Option<String>, name: Option<String>, notices: &mut Vec<Notice>) {
        let Some(purpose) = self.answers.purpose(request).cloned() else { return };
        let Some(uri) = uri else {
            self.answers.answer(request, None);
            return;
        };
        let given = name.unwrap_or_default();
        match purpose {
            Purpose::Open { extensions } => {
                let name = documents::safe_name(&given, extensions.first().map(String::as_str));
                let link = is_model_file(&name);
                let root = if link { self.folders.linked() } else { self.folders.inbox() };
                let path = documents::file_for(&root, &uri, &name);
                self.copy_in(Some(request), path, uri, name, link);
            }
            Purpose::SaveDesign => {
                let name = documents::safe_name(&given, Some("fc"));
                let path = documents::file_for(&self.folders.linked(), &uri, &name);
                if let Some(dir) = path.parent()
                    && let Err(e) = std::fs::create_dir_all(dir)
                {
                    notices.push(Notice::Failed { name, reason: e.to_string() });
                    self.answers.answer(request, None);
                    return;
                }
                let text = path.to_string_lossy().into_owned();
                self.links.link(&text, &uri, &name, Stamp::of(&path));
                self.save_links();
                self.answers.answer(request, Some(text));
            }
            Purpose::Folder => {
                self.answers.answer(request, Some(uri));
            }
            Purpose::Export => {
                let name = documents::safe_name(&given, None);
                let path = self.folders.outbox().join(request.to_string()).join(&name);
                if let Some(dir) = path.parent()
                    && let Err(e) = std::fs::create_dir_all(dir)
                {
                    notices.push(Notice::Failed { name, reason: e.to_string() });
                    self.answers.answer(request, None);
                    return;
                }
                self.outgoing.push(Outgoing::new(path.clone(), &uri, &name, Instant::now()));
                self.answers.answer(request, Some(path.to_string_lossy().into_owned()));
            }
        }
    }

    /// Another app handed over a document ("Open with"): copied in, then opened.
    fn opened(&mut self, uri: String, name: String, writable: bool) {
        let name = documents::safe_name(&name, None);
        let link = writable && is_model_file(&name);
        let root = if is_model_file(&name) { self.folders.linked() } else { self.folders.inbox() };
        let path = documents::file_for(&root, &uri, &name);
        self.copy_in(None, path, uri, name, link);
    }

    fn copy_in(&mut self, request: Option<u32>, path: PathBuf, uri: String, name: String, link: bool) {
        let done = self.done_tx.clone();
        let ctx = self.ctx.clone();
        self.copying.push(path.clone());
        self.copying_names.push(name.clone());
        let job = path.clone();
        let spawned = std::thread::Builder::new().name("document in".into()).spawn(move || {
            let result = java::copy_in(&uri, &path);
            let _ = done.send(Copied::In { request, path, uri, name, link, result });
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            log::warn!("documents: no thread for a copy: {e}");
            self.copying.retain(|p| *p != job);
            if let Some(request) = request {
                self.answers.answer(request, None);
            }
        }
    }

    fn copy_out(&mut self, path: PathBuf, uri: String, finished: impl FnOnce(Result<(), String>) -> Copied + Send + 'static) {
        let done = self.done_tx.clone();
        let ctx = self.ctx.clone();
        self.copying.push(path.clone());
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            self.copying_names.push(name.to_string());
        }
        let job = path.clone();
        let spawned = std::thread::Builder::new().name("document out".into()).spawn(move || {
            let result = java::copy_out(&path, &uri);
            let _ = done.send(finished(result));
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            log::warn!("documents: no thread for a copy: {e}");
            self.copying.retain(|p| *p != job);
        }
    }

    /// Once a frame: take up finished copies, and copy out saves and finished exports. Returns
    /// files to open and the status lines to show.
    fn tick(&mut self, busy: bool, open: &mut Vec<String>, notices: &mut Vec<Notice>) {
        while let Ok(copied) = self.done_rx.try_recv() {
            match copied {
                Copied::In { request, path, uri, name, link, result } => {
                    self.copying.retain(|p| *p != path);
                    let text = path.to_string_lossy().into_owned();
                    match result {
                        Ok(()) => {
                            if link {
                                self.links.link(&text, &uri, &name, Stamp::of(&path));
                                self.save_links();
                            }
                            match request {
                                Some(request) => self.answers.answer(request, Some(text)),
                                None => open.push(text),
                            }
                        }
                        Err(why) => {
                            notices.push(Notice::Unreadable { name, reason: why });
                            if let Some(request) = request {
                                self.answers.answer(request, None);
                            }
                        }
                    }
                }
                Copied::Saved { path, name, stamp, result } => {
                    self.copying.retain(|p| p.as_path() != Path::new(&path));
                    match result {
                        Ok(()) => {
                            self.links.copied(&path, stamp);
                            self.save_links();
                            log::info!("documents: {name} written to its document");
                            // The status said where the app's own copy went: say the document's name.
                            notices.push(Notice::Saved { name });
                        }
                        Err(why) => notices.push(Notice::NotWritten { name, reason: why }),
                    }
                }
                Copied::Created { request, name, uri } => {
                    if let Some(uri) = uri {
                        let mut extra = Vec::new();
                        self.picked(request, Some(uri), Some(name), &mut extra);
                        notices.extend(extra);
                    } else {
                        java::pick_save(request, &name, documents::mime_for(&name));
                    }
                }
                Copied::Exported { path, name, result } => {
                    self.copying.retain(|p| *p != path);
                    match result {
                        Ok(()) => notices.push(Notice::Saved { name }),
                        Err(why) => notices.push(Notice::ExportFailed { name, reason: why }),
                    }
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
            }
        }
        let now = Instant::now();
        if now.duration_since(self.checked) < CHECK_EVERY {
            return;
        }
        self.checked = now;
        if !busy {
            for (link, stamp) in self.links.changed() {
                let path = PathBuf::from(&link.path);
                if self.copying.contains(&path) {
                    continue;
                }
                let (text, name) = (link.path.clone(), link.name.clone());
                self.copy_out(path, link.uri.clone(), move |result| Copied::Saved { path: text, name, stamp, result });
            }
        }
        let mut waiting = Vec::new();
        for mut out in std::mem::take(&mut self.outgoing) {
            if self.copying.contains(&out.path) {
                waiting.push(out);
                continue;
            }
            match out.poll(now, Stamp::of(&out.path), busy) {
                State::Waiting => waiting.push(out),
                State::Written => {
                    let (path, name) = (out.path.clone(), out.name.clone());
                    self.copy_out(out.path.clone(), out.uri.clone(), move |result| Copied::Exported { path, name, result });
                }
                State::Abandoned => {
                    log::info!("documents: nothing was written for {}; its empty document goes", out.name);
                    java::delete_document(&out.uri);
                    if let Some(dir) = out.path.parent() {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
            }
        }
        self.outgoing = waiting;
    }

    /// Whether anything is still on its way to or from a document.
    fn busy(&self) -> bool {
        !self.copying.is_empty() || !self.outgoing.is_empty() || self.answers.any()
    }
}

/// The 3D view's setup on the window's device: compiled beside the window, then adopted.
struct GpuSetup {
    rs: eframe::egui_wgpu::RenderState,
    depth_bits: u8,
    samples: u32,
    supported: Vec<u32>,
}

struct Shell {
    solve: ModelApp,
    docs: Rc<RefCell<Documents>>,
    keyboard: Visibility,
    /// Text being composed on the on-screen keyboard.
    composing: bool,
    /// The last IME composing preview, committed when the keyboard hides if still composing.
    compose_pending: String,
    insets: Insets,
    pointers: Pointers,
    ctx: egui::Context,
    gpu: Option<GpuSetup>,
    /// This start's graphics, marked up once the view drew.
    graphics: graphics::Start,
    settings: PathBuf,
    /// Frames painted since the view's pipelines were adopted (the second means one was shown).
    frames_after_gpu: u32,
    /// The settings as last written: they are written when they change.
    written_prefs: Option<String>,
    prefs_checked: Instant,
    /// The first frame sets the interface scale for the screen, on a first start.
    first_start: bool,
    /// The app is in the background (saved for it, no frame since): the crash journal knows.
    away: bool,
    #[cfg(feature = "assistant")]
    /// Last known assistant busy flag, for starting / stopping the foreground service.
    assistant_was_busy: bool,
    #[cfg(feature = "assistant")]
    /// When the assistant last looked busy (debounce FGS stop on brief Ready flickers).
    assistant_busy_since: Option<Instant>,
    #[cfg(feature = "assistant")]
    assistant_idle_since: Option<Instant>,
    /// Unsaved designs from the run before are still opening (`resume::RESTORING`).
    restoring: bool,
    /// Crash summaries from the previous run; reopen/restore waits until the viewport pipeline
    /// worker is started and at least one logic frame has painted (avoids a long stall / ANR on
    /// first tap during GPU startup).
    pending_resume: Option<Vec<fieldcraft_engine::crash::Summary>>,
    /// Logic frames since `Shell::new`; resume runs once this is past the first paint.
    startup_frames: u8,
    /// Designs folder as last seen, so a change can remember or forget the save folder.
    seen_designs_folder: Option<String>,
    /// Last `screen_rect` size, to dismiss a stale keyboard request after rotation.
    last_screen_size: Option<egui::Vec2>,
}

/// How often the settings are compared with those written (they are written when they differ).
const PREFS_EVERY: Duration = Duration::from_secs(2);

impl Shell {
    fn new(
        cc: &eframe::CreationContext<'_>,
        app: AndroidApp,
        folders: Folders,
        crashed: Vec<fieldcraft_engine::crash::Summary>,
        graphics: graphics::Start,
    ) -> Result<Shell, Box<dyn std::error::Error + Send + Sync>> {
        fieldcraft_engine::crash::phase("app setup");
        java::set_wake(&cc.egui_ctx);
        #[cfg(feature = "assistant")]
        assistant::clear_stale_finished();
        let docs = Rc::new(RefCell::new(Documents::new(folders.clone(), &cc.egui_ctx)));
        let settings = folders.settings();
        let mut solve = ModelApp::new(Session::default()).with_services(services(&docs, &settings));
        solve.services.system_fonts = true;
        #[cfg(feature = "control")]
        if let Some(requests) = crate::control::start(&cc.egui_ctx) {
            solve = solve.with_control(requests);
        }
        let stored = cc.storage.is_some();
        #[cfg(feature = "assistant")]
        {
            crate::agent_net::seed_default_agents(&mut solve);
            let failed_store = solve.services.failed_tool_log.clone();
            solve.agent_chat.attach_failed_tool_store(failed_store);
        }
        let gpu = cc.wgpu_render_state.as_ref().map(|rs| {
            solve.set_wgpu(rs, DEPTH_BITS, STENCIL_BITS, 1, &cc.egui_ctx);
            solve.clear_viewport_gpu_upload_cache();
            fieldcraft_ui_egui::register_picture_drawer();
            GpuSetup { rs: rs.clone(), depth_bits: DEPTH_BITS, samples: 1, supported: vec![1] }
        });
        let _ = app;
        let mut shell = Shell {
            solve,
            docs,
            keyboard: Visibility::default(),
            composing: false,
            compose_pending: String::new(),
            insets: Insets::default(),
            pointers: Pointers::default(),
            ctx: cc.egui_ctx.clone(),
            gpu,
            graphics,
            settings,
            frames_after_gpu: 0,
            written_prefs: None,
            prefs_checked: Instant::now(),
            first_start: !stored,
            away: false,
            #[cfg(feature = "assistant")]
            assistant_was_busy: false,
            #[cfg(feature = "assistant")]
            assistant_busy_since: None,
            #[cfg(feature = "assistant")]
            assistant_idle_since: None,
            restoring: false,
            pending_resume: Some(crashed),
            startup_frames: 0,
            seen_designs_folder: None,
            last_screen_size: None,
        };
        if let Some((requested, previous)) = &shell.graphics.reverted {
            shell.solve.set_status(format!("Graphics: {requested} failed; using {previous}"), true);
        }
        fieldcraft_engine::crash::phase("first frame");
        Ok(shell)
    }

    /// Keep the remembered save folder in step with Preferences › Design › Designs folder.
    /// A folder chosen there is a content URI. Clearing the setting forgets the folder, so the
    /// next save asks where to put the file. Another folder browse does not change this setting.
    fn sync_default_folder(&mut self) {}

    /// Crash summaries and recovery list after the first frame is up.
    fn resume(&mut self, crashed: &[fieldcraft_engine::crash::Summary]) {
        self.solve.announce_crashes(crashed);
        if let Some(dir) = fieldcraft_engine::autosave::default_dir() {
            let listed = self.solve.session.execute("file.recovery.list", &serde_json::json!({"dir": dir}));
            let n = listed.ok().and_then(|v| v.as_array().map(Vec::len)).unwrap_or(0);
            if n > 0 {
                self.solve.set_status(format!("{n} autosaved model(s) can be recovered: File › Recover…"), false);
            }
        }
        self.solve.launch_start();
    }

    /// Viewport GPU was set up in [`Shell::new`]; nothing async to poll here.
    fn gpu_step(&mut self) {
        if self.gpu.take().is_some() {
            self.frames_after_gpu = 1;
            fieldcraft_engine::crash::phase(fieldcraft_engine::crash::RUNNING);
        }
    }

    fn merge_typed_event(&mut self, raw: &mut egui::RawInput, typed: Typed, modifiers: egui::Modifiers) {
        if let Typed::Compose { text } = &typed {
            self.compose_pending = text.clone();
        } else if matches!(typed, Typed::Commit { .. }) {
            self.compose_pending.clear();
        }
        crate::keyboard_merge::merge_typed(raw, typed, modifiers, &mut self.composing);
    }

    /// The events the Activity queued: documents, typing, insets.
    fn platform_events(&mut self, raw: &mut egui::RawInput, modifiers: egui::Modifiers) {
        let mut notices = Vec::new();
        let mut open = Vec::new();
        let queued = java::take_events();
        for event in &queued {
            if event.get("kind").and_then(serde_json::Value::as_str) != Some("typed") {
                continue;
            }
            match event.get("typed").cloned().map(serde_json::from_value::<Typed>) {
                Some(Ok(typed)) => self.merge_typed_event(raw, typed, modifiers),
                _ => log::warn!("Android: typing that doesn't read"),
            }
        }
        for event in queued {
            let kind = event.get("kind").and_then(serde_json::Value::as_str).map(str::to_string);
            match kind.as_deref() {
                Some("insets") => match serde_json::from_value::<Insets>(event) {
                    Ok(insets) => {
                        if self.insets.keyboard_up() && !insets.keyboard_up() {
                            self.keyboard.closed();
                            if self.composing && !self.compose_pending.is_empty() {
                                crate::keyboard_merge::merge_typed(
                                    raw,
                                    Typed::Commit { text: self.compose_pending.clone() },
                                    modifiers,
                                    &mut self.composing,
                                );
                                self.compose_pending.clear();
                            }
                        }
                        self.insets = insets;
                    }
                    Err(e) => log::warn!("Android: insets that don't read: {e}"),
                },
                Some("typed") => {}
                Some("picked") => {
                    let request = event.get("request").and_then(serde_json::Value::as_u64).and_then(|r| u32::try_from(r).ok());
                    let text = |key: &str| event.get(key).and_then(serde_json::Value::as_str).map(str::to_string);
                    if let Some(request) = request {
                        self.docs.borrow_mut().picked(request, text("uri"), text("name"), &mut notices);
                    }
                }
                Some("folder") => {
                    let uri = event.get("uri").and_then(serde_json::Value::as_str).map(str::to_string);
                    self.docs.borrow_mut().folder_picked(uri);
                }
                Some("opened") => {
                    let text = |key: &str| event.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
                    let writable = event.get("writable").and_then(serde_json::Value::as_bool).unwrap_or(false);
                    if !text("uri").is_empty() {
                        self.docs.borrow_mut().opened(text("uri"), text("name"), writable);
                    }
                }
                #[cfg(feature = "assistant")]
                Some("assistant_stop") => {
                    log::info!("Android: assistant stop from notification");
                    fieldcraft_ui_egui::agent_chat::cancel(&mut self.solve);
                    assistant::finish_forced(false, "Assistant cancelled.");
                    self.assistant_was_busy = false;
                    self.assistant_idle_since = None;
                }
                #[cfg(feature = "assistant")]
                Some("assistant_approval") => {
                    let id = event.get("id").and_then(serde_json::Value::as_u64).unwrap_or(0);
                    let allow = event.get("allow").and_then(serde_json::Value::as_bool).unwrap_or(false);
                    log::info!("Android: assistant approval id={id} allow={allow}");
                    fieldcraft_ui_egui::agent_chat::approve(&mut self.solve, id, allow);
                    assistant::clear_approval_notice();
                }
                _ => {}
            }
        }
        let busy = self.solve.file_picker_busy();
        {
            let mut docs = self.docs.borrow_mut();
            let names = std::mem::take(&mut docs.copying_names);
            for name in names {
                notices.push(Notice::Copying { name });
            }
            docs.tick(busy, &mut open, &mut notices);
        }
        for file in open {
            log::info!("Android: opening {file}, which another app handed over");
            self.solve.open_chosen_file(&file);
        }
        for notice in notices {
            notice.show(&mut self.solve);
        }
    }

    /// The settings, written when they changed (eframe's own save comes when the app goes into
    /// the background).
    fn write_prefs(&mut self, storage: &mut dyn eframe::Storage, force: bool) {
        if !force && self.prefs_checked.elapsed() < PREFS_EVERY {
            return;
        }
        self.prefs_checked = Instant::now();
        let Ok(prefs) = self.solve.try_prefs() else { return };
        if self.written_prefs.as_deref() == Some(prefs.as_str()) && !force {
            return;
        }
        storage.set_string(fieldcraft_ui_egui::prefs::STORAGE_KEY, prefs.clone());
        storage.flush();
        self.written_prefs = Some(prefs);
    }

    /// A first start's settings for a touch screen, kept as any other setting once chosen: the
    /// interface scale (the desktop's layout wants about 1000 points across, and a finger bigger
    /// controls than a mouse; a phone's layout is made for its narrow window, and takes text to
    /// the 14 dp a phone's own apps read at), and fingers that move the view (one orbits, two pan
    /// and pinch to zoom), as a tablet's other apps do. A pen's taps and Pencil mode stay as
    /// everywhere: the first pen offers Pencil mode (`pen_offer`).
    fn on_first_start(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.first_start) {
            return;
        }
        let screen = ctx.content_rect().size() * ctx.zoom_factor();
        let across = screen.x.max(screen.y);
        if across.is_finite() && across > 0.0 {
            let window = ctx.viewport_rect().size() * ctx.zoom_factor();
            let scale = if fieldcraft_ui_egui::phone::phone_sized(window.x, window.y) { PHONE_SCALE } else { (across / 1000.0).clamp(1.0, 1.25) };
            let ui_scale = (scale * 20.0).round() / 20.0;
            self.solve.set_ui_scale(ui_scale);
            log::info!("Android: interface scale {} for a screen {across:.0} points across", self.solve.ui_scale());
        }
    }

    /// Returning installs keep eframe storage, so `on_first_start` may not run; always widen the
    /// click window (egui's default 0.8 s loses deliberate phone taps around 0.85 s).
    fn apply_touch_input_options(&self, ctx: &egui::Context) {
        fieldcraft_ui_egui::input_trace::apply_android_touch_options(ctx);
    }

    /// The layout follows the window's size in dp every frame, so a turn, a split screen or a
    /// fold changes it at once: a phone-sized window has the phone layout
    /// (`fieldcraft_ui_egui::phone`) and the application bar's compact order, a wider one the
    /// tablet's, as before.
    fn follow_window_size(&mut self, ctx: &egui::Context) {
        let window = ctx.viewport_rect().size() * ctx.zoom_factor();
        let phone = fieldcraft_ui_egui::phone::phone_sized(window.x, window.y);
        if phone != self.solve.phone.active() {
            log::info!("Android: the {} layout for a window {:.0} by {:.0} dp", if phone { "phone" } else { "tablet" }, window.x, window.y);
        }
        let keyboard = self.insets.keyboard_up() && ctx.egui_wants_keyboard_input();
        fieldcraft_ui_egui::phone::set_phone_layout(&mut self.solve, phone, keyboard);
    }

    /// The safe area as egui takes it, and the strips outside it painted as the app bar is.
    fn paint_outside_content(&self, ui: &egui::Ui) {
        let screen = ui.ctx().content_rect().expand2(egui::vec2(0.0, 0.0));
        let full = ui.max_rect();
        let color = Tokens::get().app_bar;
        let painter = ui.painter();
        for strip in [
            egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, screen.min.y)),
            egui::Rect::from_min_max(egui::pos2(full.min.x, screen.max.y), full.max),
            egui::Rect::from_min_max(egui::pos2(full.min.x, screen.min.y), egui::pos2(screen.min.x, screen.max.y)),
            egui::Rect::from_min_max(egui::pos2(screen.max.x, screen.min.y), egui::pos2(full.max.x, screen.max.y)),
        ] {
            if strip.is_positive() {
                painter.rect_filled(strip, 0.0, color);
            }
        }
    }

    /// The on-screen keyboard follows the app's request for text input, and copied text goes to
    /// the system clipboard.
    fn after_frame(&mut self, ctx: &egui::Context) {
        let field = if ctx.egui_wants_keyboard_input() { ctx.output(|o| o.ime.as_ref().map(|ime| ime.rect)) } else { None };
        let (taps, now) = ctx.input(|i| (keyboard::taps(&i.events), i.time));
        if let Some(show) = self.keyboard.frame(field, &taps, now) {
            java::show_keyboard(show);
        }
        if self.keyboard.going(field) {
            ctx.request_repaint_after(Duration::from_secs_f64(keyboard::GAP));
        }
        let copied: Vec<String> = ctx.output(|o| {
            o.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None }).collect()
        });
        if let Some(text) = copied.last().filter(|t| !t.is_empty()) {
            java::set_clipboard(text);
        }
    }
}

/// The host services: the system's document pickers ([`Documents`]) and the graphics settings.
fn services(docs: &Rc<RefCell<Documents>>, settings: &Path) -> Services {
    let docs = docs.clone();
    let pick_file: Option<PickFile> = Some(Box::new(move |request| -> PickerFuture {
        match request {
            FilePicker::Open { filters } => docs.borrow_mut().pick_open(&filters),
            FilePicker::Save { name, filters } => {
                let exts: Vec<&str> = filters.iter().flat_map(|f| f.extensions.iter().map(String::as_str)).collect();
                docs.borrow_mut().pick_save(&name, &exts)
            }
        }
    }));
    #[cfg(feature = "assistant")]
    {
        let secrets = std::sync::Arc::new(crate::agent_net::FileSecrets::new(settings.join("agent-keys.json")));
        let failed_tool_log = std::sync::Arc::new(crate::agent_net::FileFailedTools::new(settings.join("agent-failed-tools.json")));
        return Services {
            pick_file,
            agent_http: Some(std::sync::Arc::new(crate::agent_net::agent_http)),
            agent_http_stream: Some(std::sync::Arc::new(crate::agent_net::agent_http_stream)),
            secrets: Some(secrets),
            failed_tool_log: Some(failed_tool_log),
            ..Default::default()
        };
    }
    #[cfg(not(feature = "assistant"))]
    {
        let _ = settings;
        Services { pick_file, ..Default::default() }
    }
}

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // `away` clears in `ui` (only runs with a window). Background `RunLogicNow` must not
        // pretend the app is in the foreground for the crash journal.
        self.solve.session.crash_journal = fieldcraft_engine::crash::enabled();
        // Start the viewport pipeline worker before reopen/restore so the first frames stay
        // responsive (avoids a long ANR on first tap while SwiftShader compiles shaders).
        self.gpu_step();
        self.startup_frames = self.startup_frames.saturating_add(1);
        // Frame 1: spawn the GPU worker and paint. Frame 2+: reopen/restore crashed designs.
        let gpu_ready = self.gpu.is_some();
        if self.startup_frames >= 2
            && gpu_ready
            && let Some(crashed) = self.pending_resume.take()
        {
            self.resume(&crashed);
        } else if self.pending_resume.is_some() {
            ctx.request_repaint();
        }
        #[cfg(feature = "assistant")]
        let stop_now = assistant::take_stop_requested();
        #[cfg(feature = "assistant")]
        if stop_now {
            log::info!("Android: assistant stop (native flag)");
            fieldcraft_ui_egui::agent_chat::cancel(&mut self.solve);
        }
        #[cfg(feature = "assistant")]
        if let Some((id, allow)) = assistant::take_approval() {
            log::info!("Android: assistant approval id={id} allow={allow} (native)");
            fieldcraft_ui_egui::agent_chat::approve(&mut self.solve, id, allow);
            assistant::clear_approval_notice();
        }
        self.sync_default_folder();
        self.solve.logic(ctx);
        #[cfg(feature = "assistant")]
        if stop_now {
            // Tear down the FGS after logic so a still-Busy tick cannot re-promote it.
            assistant::finish_forced(false, "Assistant cancelled.");
            self.assistant_was_busy = false;
            self.assistant_idle_since = None;
        } else {
            self.assistant_fgs_tick();
        }
        if self.restoring {
            self.restoring = false;
            if let Some(dir) = fieldcraft_engine::autosave::default_dir() {
                resume::end_restoring(&dir);
            }
        }
        if self.solve.quit_requested {
            java::quit();
        }
        if self.docs.borrow().busy() {
            ctx.request_repaint_after(CHECK_EVERY);
        }
    }

    fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.pointers.note(event, self.ctx.pixels_per_point());
        if matches!(event, winit::event::WindowEvent::Resized(_) | winit::event::WindowEvent::ScaleFactorChanged { .. }) {
            self.solve.clear_viewport_gpu_upload_cache();
            self.ctx.request_repaint();
        }
        None
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let modifiers = ctx.input(|i| i.modifiers);
        self.platform_events(raw, modifiers);
        let ppp = ctx.pixels_per_point();
        let height = raw.screen_rect.map_or(0.0, |r| r.height() * ppp);
        raw.safe_area_insets = Some(self.insets.safe_area(ppp, height));
        if let Some(r) = raw.screen_rect {
            let size = r.size();
            if self.last_screen_size.is_some_and(|prev| (prev - size).length_sq() > 1.0) {
                self.keyboard.closed();
                // Stale IME heights (common after rotation) shrink the phone layout and viewport.
                if self.insets.keyboard > 0.0 {
                    self.insets.keyboard = 0.0;
                }
            }
            self.last_screen_size = Some(size);
        }
        for event in &mut raw.events {
            // The system's Back is Escape: it closes the menu, dialog or tool that is open, as
            // Escape does, and does nothing when nothing is (the app stays where it is).
            if let egui::Event::Key { key, .. } = event
                && *key == egui::Key::BrowserBack
            {
                *key = egui::Key::Escape;
            }
        }
        // Paste (Ctrl+V on a keyboard) reads the system clipboard; egui's own is the app's alone.
        let pasting =
            raw.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command));
        if pasting && let Some(text) = java::clipboard() {
            raw.events.retain(|e| !matches!(e, egui::Event::Paste(_)));
            raw.events.push(egui::Event::Paste(text));
        }
        window_chrome::collapse_pointer_motion(ctx, raw);
        let frame = self.pointers.take();
        let pen_touches = self.solve.pointers.pen_touch_ids(&frame, &raw.events);
        let marked_stale = fieldcraft_ui_egui::settings::take_settings_stale_press_clear(&mut self.solve);
        if marked_stale {
            window_chrome::mark_input_stale(ctx);
        }
        if marked_stale && (self.composing || ctx.egui_wants_keyboard_input()) {
            crate::keyboard_merge::flush_compose_before_stale(raw, &mut self.composing, &mut self.compose_pending, modifiers);
        }
        self.apply_touch_input_options(ctx);
        fieldcraft_ui_egui::input_trace::hook_before(&self.solve, ctx, raw, frame.events.len(), pen_touches.len(), marked_stale);
        window_chrome::release_stale_input_with_tracked_buttons_and_pen_touches(ctx, raw, &pen_touches);
        self.solve.raw_input_hook_with_pointers(ctx, raw, frame);
        fieldcraft_ui_egui::input_trace::hook_after(&self.solve, ctx, raw);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // A paint pass means the window is back: leave the background journal state.
        if std::mem::take(&mut self.away) {
            #[cfg(feature = "assistant")]
            assistant::set_away(false);
            fieldcraft_engine::crash::background(false);
        }
        self.apply_touch_input_options(&ctx);
        self.on_first_start(&ctx);
        self.follow_window_size(&ctx);
        self.paint_outside_content(ui);
        let content = ctx.content_rect();
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| self.solve.ui(ui));
        let _ = frame;
        self.after_frame(&ctx);
        if self.frames_after_gpu > 0 && ctx.current_pass_index() == 0 {
            self.frames_after_gpu += 1;
            if self.frames_after_gpu == 3 && !self.graphics.record.up {
                graphics::came_up(&self.settings, &mut self.graphics);
                log::info!("graphics: the view is up on {}", self.graphics.record.tried);
            }
        }
        if let Some(storage) = frame.storage_mut() {
            self.write_prefs(storage, false);
        }
    }

    /// Settings are written when they change ([`Shell::write_prefs`]): eframe's own save is the
    /// one when the app goes into the background, below, which waits for a save under way.
    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(24 * 60 * 60)
    }

    /// The app is going into the background (its window is gone): everything is written now,
    /// since Android may end it there without another word.
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.write_prefs(storage, true);
        // Headless pictures must not need a visible surface while Suspended; the viewport falls
        // back to the CPU rasterizer until the window is back.
        self.solve.clear_viewport_gpu_upload_cache();
        self.solve.viewport.gpu = None;
        // Android ends apps in the background without notice: that is no crash to report.
        fieldcraft_engine::crash::background(true);
        self.away = true;
        #[cfg(feature = "assistant")]
        {
            assistant::set_away(true);
            let busy = assistant_busy(&self.solve);
            if self.assistant_was_busy || busy {
                assistant::start_working(&assistant_step(&self.solve));
                assistant::wake_logic();
            }
        }
        log::info!("Android: state saved for the background ({} thread-local keys in use)", tls_keys::in_use());
        log::logger().flush();
    }

    fn on_exit(&mut self) {
        #[cfg(feature = "assistant")]
        if assistant::fgs_up() {
            assistant::finish(false, "FieldCraft closed while the assistant was working.");
        }
        if !fieldcraft_engine::capture::close(Duration::from_secs(3)) {
            log::warn!("a picture was still being drawn as the app closed");
        }
        fieldcraft_engine::crash::end_session();
    }
}

#[cfg(feature = "assistant")]
fn assistant_busy(app: &ModelApp) -> bool {
    matches!(app.agent_chat.state(), fieldcraft_ui_egui::agent_chat::State::Busy | fieldcraft_ui_egui::agent_chat::State::Starting)
}

#[cfg(feature = "assistant")]
fn assistant_step(app: &ModelApp) -> String {
    use fieldcraft_ui_egui::agent_chat::Item;
    for item in app.agent_chat.items.iter().rev() {
        if let Item::Tool { title, kind, status, .. } = item {
            let done = matches!(
                status,
                Some(fieldcraft_ui_egui::agent_chat::backend::ToolStatus::Completed)
                    | Some(fieldcraft_ui_egui::agent_chat::backend::ToolStatus::Failed)
            );
            if !done {
                let label = if title.is_empty() { kind.as_str() } else { title.as_str() };
                return format!("Running {label}…");
            }
        }
    }
    "Running tools…".into()
}

#[cfg(feature = "assistant")]
fn assistant_finish_summary(app: &ModelApp, ok: bool) -> String {
    use fieldcraft_ui_egui::agent_chat::Item;
    if app.agent_chat.is_stopped() {
        return "Assistant cancelled.".into();
    }
    if !ok {
        for item in app.agent_chat.items.iter().rev() {
            if let Item::Agent { text, thought: false, .. } = item
                && !text.trim().is_empty()
            {
                return text.lines().next().unwrap_or(text).trim().to_string();
            }
        }
        return "The assistant run failed.".into();
    }
    for item in app.agent_chat.items.iter().rev() {
        if let Item::Agent { text, thought: false, .. } = item
            && !text.trim().is_empty()
        {
            return text.lines().next().unwrap_or(text).trim().to_string();
        }
    }
    "Tap to open the chat.".into()
}

#[cfg(feature = "assistant")]
fn pending_approval(app: &ModelApp) -> Option<(u64, String)> {
    use fieldcraft_ui_egui::agent_chat::Item;
    for item in app.agent_chat.items.iter().rev() {
        if let Item::Approval { id, title, answer: None, .. } = item {
            return Some((*id, title.clone()));
        }
    }
    None
}

#[cfg(feature = "assistant")]
impl Shell {
    /// Promote / update / stop the assistant foreground service from the chat's busy state.
    fn assistant_fgs_tick(&mut self) {
        let busy = assistant_busy(&self.solve);
        let now = Instant::now();
        if let Some((id, title)) = pending_approval(&self.solve) {
            assistant::notify_approval(id, &title);
        } else {
            assistant::clear_approval_notice();
        }
        if busy {
            self.assistant_idle_since = None;
            if self.assistant_busy_since.is_none() {
                self.assistant_busy_since = Some(now);
            }
            let step = assistant_step(&self.solve);
            if !self.assistant_was_busy {
                assistant::start_working(&step);
            } else {
                assistant::update_progress(&step);
            }
            self.assistant_was_busy = true;
            return;
        }
        self.assistant_busy_since = None;
        // Debounce Ready flickers; Stop finishes immediately once the turn is idle.
        let stopped = self.solve.agent_chat.is_stopped();
        let idle_for = match self.assistant_idle_since {
            Some(since) => now.saturating_duration_since(since),
            None => {
                self.assistant_idle_since = Some(now);
                Duration::ZERO
            }
        };
        let ready_to_finish = self.assistant_was_busy && (stopped || idle_for >= Duration::from_millis(400));
        if ready_to_finish {
            let ok = !stopped && self.solve.agent_chat.state() != fieldcraft_ui_egui::agent_chat::State::Failed;
            let summary = assistant_finish_summary(&self.solve, ok);
            assistant::finish(ok, &summary);
            self.assistant_was_busy = false;
            self.assistant_idle_since = None;
        }
    }
}
