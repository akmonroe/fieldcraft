//! Phone layout for Android (and narrow windows): bottom workspace bar, edge drawers for the
//! browser and history, full-width viewport, touch-sized controls. See SolidCraft `phone.rs`
//! (MIT OR Apache-2.0) for the fuller CAD-oriented version.

use egui::{Color32, Pos2, Rect, Sense, pos2, vec2};
use fieldcraft_engine::catalogue::Workspace;
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as kit;
use crate::ModelApp;
use crate::browser;
use crate::context;
use crate::files;
use crate::palette;
use crate::privacy;
use crate::report;
use crate::settings;
use crate::timeline;
use crate::viewport;

/// Android compact window thresholds (dp).
pub fn phone_sized(width_dp: f32, height_dp: f32) -> bool {
    let usable = |v: f32| v.is_finite() && v > 0.0;
    usable(width_dp) && usable(height_dp) && (width_dp < 600.0 || height_dp < 480.0)
}

const TARGET: f32 = 48.0;
const BAR: f32 = 58.0;
const RAIL: f32 = 64.0;
const SIDE_WIDTH: f32 = 340.0;
const SLIDE: f32 = 0.18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drawer {
    Browser,
    History,
}

#[derive(Default)]
pub struct State {
    on: bool,
    keyboard: bool,
    open: Option<Drawer>,
    shown: Option<Drawer>,
    pull: f32,
    frame: Option<Frame>,
}

impl State {
    pub fn active(&self) -> bool {
        self.on
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub domain: Rect,
    pub bar: Rect,
    pub view: Rect,
    pub landscape: bool,
}

impl Frame {
    fn new(domain: Rect, keyboard: bool) -> Frame {
        let landscape = domain.width() > domain.height();
        if keyboard {
            return Frame { domain, bar: Rect::NOTHING, view: domain, landscape };
        }
        let (bar, view) = if landscape {
            let right = (domain.left() + RAIL).min(domain.right());
            (Rect::from_min_max(domain.min, pos2(right, domain.bottom())), Rect::from_min_max(pos2(right, domain.top()), domain.max))
        } else {
            let top = (domain.bottom() - BAR).max(domain.top());
            (Rect::from_min_max(pos2(domain.left(), top), domain.max), Rect::from_min_max(domain.min, pos2(domain.right(), top)))
        };
        Frame { domain, bar, view, landscape }
    }

    fn drawer_rect(&self, drawer: Drawer) -> Rect {
        let view = self.view;
        let side = (view.width() * 0.86).min(SIDE_WIDTH);
        match drawer {
            Drawer::Browser => Rect::from_min_size(view.min, vec2(side, view.height())),
            Drawer::History if self.landscape => {
                let h = 104.0_f32.min(view.height());
                Rect::from_min_max(pos2(view.left(), view.bottom() - h), view.max)
            }
            Drawer::History => {
                let h = (view.height() * 0.5).max(TARGET * 2.0);
                Rect::from_min_max(pos2(view.left(), view.bottom() - h), view.max)
            }
        }
    }

    fn slid(&self, drawer: Drawer, away: f32) -> Rect {
        let rect = self.drawer_rect(drawer);
        match drawer {
            Drawer::Browser => rect.translate(vec2(-away, 0.0)),
            Drawer::History => rect.translate(vec2(0.0, away)),
        }
    }

    fn travel(&self, drawer: Drawer) -> f32 {
        match drawer {
            Drawer::Browser => self.drawer_rect(drawer).width(),
            Drawer::History => self.drawer_rect(drawer).height(),
        }
    }

    fn edge_buttons(&self, count: usize) -> Rect {
        let gap = Tokens::get().space_4;
        let height = count as f32 * TARGET + count.saturating_sub(1) as f32 * gap;
        Rect::from_min_size(self.view.min + vec2(gap, gap), vec2(TARGET, height))
    }
}

pub fn set_phone_layout(app: &mut ModelApp, on: bool, keyboard: bool) {
    let was = app.phone.on;
    if was != on {
        app.phone.open = None;
        app.phone.shown = None;
        app.phone.pull = 0.0;
        app.phone.frame = None;
        if on {
            app.ui.browser_collapsed = true;
            app.ui.browser_float = false;
            app.ui.status_bar = false;
        }
    }
    app.phone.on = on;
    app.phone.keyboard = on && keyboard;
}

pub(crate) fn close(app: &mut ModelApp) {
    app.phone.open = None;
}

fn open(app: &mut ModelApp, drawer: Drawer) {
    app.phone.open = Some(drawer);
    app.phone.shown = Some(drawer);
    app.phone.pull = 0.0;
}

fn toggle(app: &mut ModelApp, drawer: Drawer) {
    if app.phone.open == Some(drawer) {
        close(app);
    } else {
        open(app, drawer);
    }
}

fn slide(ctx: &egui::Context, shown: Option<Drawer>, open: bool) -> f32 {
    match shown {
        Some(_) => ctx.animate_bool_with_time(egui::Id::new("fc_phone_drawer"), open, SLIDE),
        None => {
            ctx.animate_bool_with_time(egui::Id::new("fc_phone_drawer"), false, 0.0);
            0.0
        }
    }
}

fn prepare(app: &mut ModelApp, ctx: &egui::Context, domain: Rect) -> Frame {
    let frame = Frame::new(domain, app.phone.keyboard);
    app.phone.frame = Some(frame);
  let menu_open = egui::Popup::is_any_open(ctx) || app.ui.menu.is_some() || app.prompt.is_some() || app.settings.open;
    if app.phone.open.is_some() && !menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        close(app);
    }
    let shown = slide(ctx, app.phone.shown, app.phone.open.is_some());
    if shown <= 0.0 && app.phone.open.is_none() {
        app.phone.shown = None;
        app.phone.pull = 0.0;
    }
    frame
}

/// Lay out the workspace for a phone-sized window (called from [`crate::ModelApp`] `shell`).
pub(crate) fn shell(app: &mut ModelApp, ui: &mut egui::Ui) {
    context::clear_stale_hover(app);
    app.shell.clear(app.ui.history_dock);
    let domain = ui.available_rect_before_wrap();
    let frame = prepare(app, ui.ctx(), domain);
    if frame.bar.is_positive() {
        app.place("phone:bar", frame.bar);
    }
    let mut viewport_ui = ui.new_child(egui::UiBuilder::new().id_salt("fc_phone_view").max_rect(frame.view));
    viewport::show(app, &mut viewport_ui);
    if frame.bar.is_positive() {
        workspace_bar(app, ui, &frame);
    }
    edge_buttons(app, ui.ctx(), &frame);
    drawer(app, ui.ctx(), &frame);
    palette::popup(app, ui.ctx());
    files::show(app, ui.ctx());
    report::show(app, ui.ctx());
    app.ask_consent();
    privacy::show(app, ui.ctx());
    settings::show(app, ui.ctx());
}

fn workspace_bar(app: &mut ModelApp, ui: &mut egui::Ui, frame: &Frame) {
    let t = Tokens::get();
    let rect = frame.bar;
    ui.painter().rect_filled(rect, 0.0, t.app_bar);
    let workspaces = [Workspace::Prepare, Workspace::Model, Workspace::Analysis, Workspace::Results];
    let n = workspaces.len() as f32;
    let gap = t.space_4;
    let cell = if frame.landscape {
        (rect.height() - gap * (n + 1.0)) / n
    } else {
        (rect.width() - gap * (n + 1.0)) / n
    };
    let mut chosen = None;
    for (i, ws) in workspaces.iter().enumerate() {
        let r = if frame.landscape {
            let y = rect.top() + gap + i as f32 * (cell + gap);
            Rect::from_min_size(pos2(rect.left() + gap, y), vec2(rect.width() - 2.0 * gap, cell))
        } else {
            let x = rect.left() + gap + i as f32 * (cell + gap);
            Rect::from_min_size(pos2(x, rect.top() + gap), vec2(cell, rect.height() - 2.0 * gap))
        };
        let on = app.ui.workspace == *ws;
        let resp = ui.interact(r, ui.id().with(i), Sense::click());
        ui.painter().rect_filled(r, t.radius_md, if on { t.selected_bg } else { t.panel });
        let label = ws.label();
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(13.0), t.text);
        if resp.clicked() {
            chosen = Some(*ws);
        }
    }
    if let Some(ws) = chosen {
        app.ui.select_workspace(ws);
    }
}

fn edge_buttons(app: &mut ModelApp, ctx: &egui::Context, frame: &Frame) {
    let drawers = [Drawer::Browser, Drawer::History];
    let column = frame.edge_buttons(drawers.len());
    let gap = Tokens::get().space_4;
    let mut clicked = None;
    egui::Area::new(egui::Id::new("fc_phone_edge"))
        .fixed_pos(column.min)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.set_min_size(column.size());
            for (i, drawer) in drawers.iter().enumerate() {
                let rect = Rect::from_min_size(column.min + vec2(0.0, i as f32 * (TARGET + gap)), vec2(TARGET, TARGET));
                let title = match drawer {
                    Drawer::Browser => "Model browser",
                    Drawer::History => "History",
                };
                let on = app.phone.open == Some(*drawer);
                let resp = ui.interact(rect, ui.id().with(i), Sense::click());
                let circle = rect.shrink(Tokens::get().space_3);
                let fill = if on { Tokens::get().selected_bg } else { Tokens::get().panel };
                ui.painter().circle_filled(circle.center(), circle.width() * 0.5, fill);
                ui.painter().text(circle.center(), egui::Align2::CENTER_CENTER, drawer.icon(), egui::FontId::proportional(18.0), Tokens::get().text);
                if resp.clicked() {
                    clicked = Some(*drawer);
                }
                resp.on_hover_text(title);
            }
        });
    if let Some(drawer) = clicked {
        toggle(app, drawer);
    }
}

impl Drawer {
    fn icon(self) -> &'static str {
        match self {
            Self::Browser => "☰",
            Self::History => "⏱",
        }
    }
}

fn drawer(app: &mut ModelApp, ctx: &egui::Context, frame: &Frame) {
    let Some(shown) = app.phone.shown else { return };
    let open = app.phone.open.is_some();
    let t = slide(ctx, Some(shown), open);
    if t <= 0.0 {
        return;
    }
    let travel = frame.travel(shown);
    let away = (1.0 - t) * travel - app.phone.pull.min(travel);
    let rect = frame.slid(shown, away);
    let scrim = frame.domain;
    let scrim_alpha = (t * 0.45 * 255.0) as u8;
    ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("fc_phone_scrim")))
        .rect_filled(scrim, 0.0, Color32::from_black_alpha(scrim_alpha));
    let tkn = Tokens::get();
    kit::Container::new(ctx, kit::Surface::Panel)
        .area(egui::Id::unique("fc_phone_drawer"))
        .fixed_pos(rect.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            ui.painter().rect_filled(ui.max_rect(), tkn.radius_md, tkn.panel);
            let close_btn = kit::button(ui, "Close", kit::Button::Normal);
            if close_btn.clicked() {
                close(app);
            }
            match shown {
                Drawer::Browser => {
                    browser::header_title(app, ui);
                    browser::body(app, ui);
                }
                Drawer::History => timeline::body(app, ui, true),
            }
        });
    if ctx.input(|i| i.pointer.any_pressed()) {
        let pos = ctx.input(|i| i.pointer.interact_pos());
        if pos.is_some_and(|p| !rect.contains(p)) {
            close(app);
        }
    }
}