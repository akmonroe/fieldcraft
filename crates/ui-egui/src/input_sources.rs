//! Raw pointer input with its source kept: mouse, pen, eraser or touch, with everything the
//! platform says about each contact (pressure, tilt, twist, contact size, coalesced and
//! predicted samples).
//!
//! The rule (docs/input-sources.md): never normalize the source away. egui gets its usual events
//! for widgets; beside them each platform fills a [`PointerFrame`] from its own events (the web
//! app from the canvas's PointerEvents, the desktop app from winit) and hands it to the app before
//! each frame (`SolveApp::raw_input_hook_with_input`). Tools and navigation read the source from
//! here instead of guessing it from egui's merged pointer.
//!
//! Everything here comes from the platform and is treated as hostile: positions that are not
//! finite drop the event, numbers are clamped to their documented ranges, and the frame keeps at
//! most [`MAX_EVENTS`] events with at most [`MAX_SAMPLES`] coalesced and [`MAX_PREDICTED`]
//! predicted samples each.

use egui::{Event, PointerButton, Pos2, Vec2};

/// What the platform knows about taps each frame ([`Pointers::begin_frame`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlatformTaps {
    pub pen_press: Option<Pos2>,
    pub pen_release: Option<Pos2>,
    pub finger_down: Option<Pos2>,
    pub pen_down: bool,
    pub stylus: Vec<egui::TouchId>,
    pub lost: bool,
}

/// How far a pen tip's lift may be from the release egui sees and still be the pen's, in points.
const PEN_RELEASE_SLOP: f32 = 12.0;

fn is_pen_release(pen: Option<Pos2>, at: Pos2) -> bool {
    pen.is_some_and(|pen| pen.is_finite() && at.is_finite() && pen.distance(at) <= PEN_RELEASE_SLOP)
}

/// The most events one frame keeps. Moves past it are dropped (and counted); downs, ups and
/// cancels have [`MAX_STATE_EVENTS`] more room, so a contact's start and end survive a flood.
pub const MAX_EVENTS: usize = 1024;
/// Extra room for state changes (down, up, cancel, enter, leave) once [`MAX_EVENTS`] is reached.
pub const MAX_STATE_EVENTS: usize = 256;
/// The most coalesced samples kept with one event.
pub const MAX_SAMPLES: usize = 64;
/// The most predicted samples kept with one event.
pub const MAX_PREDICTED: usize = 16;
/// The most contacts followed at once.
pub const MAX_CONTACTS: usize = 32;
/// The most touches the platform names with a source in one frame.
pub const MAX_TOUCH_SOURCES: usize = 32;
/// How far a bare pen tip may slide between press and lift and still click, in points: what
/// Chromium's gesture detector allows a stylus. A tip slides a little as it lands on glass, often
/// more than egui's 6-point mouse click distance.
pub const PEN_CLICK_DIST: f32 = 12.0;
/// The largest coordinate, in points, a position may have.
const MAX_COORD: f32 = 1.0e6;
/// The largest contact width or height, in points.
const MAX_CONTACT: f32 = 1.0e4;

/// What made the input. Kept as the platform said: a pen is never turned into a mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Mouse,
    /// A pen's tip (or its barrel buttons).
    Pen,
    /// A pen's eraser end, or its eraser button held.
    Eraser,
    Touch,
    /// The platform did not say.
    Unknown,
}

/// What happened to the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// A button went down or a contact touched.
    Down,
    /// It moved, held or hovering.
    Move,
    /// A button was let go or a contact lifted.
    Up,
    /// The platform took the contact back (a system gesture, a lost capture): no `Up` follows.
    Cancel,
    /// A hovering pointer came over the canvas.
    Enter,
    /// It left the canvas.
    Leave,
}

/// A pen's angle, both ways the platforms report it. Each part is `None` when the platform
/// didn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tilt {
    /// Degrees from the screen's normal toward +x, -90..=90.
    pub x: Option<f32>,
    /// Degrees from the screen's normal toward +y (down the screen), -90..=90.
    pub y: Option<f32>,
    /// Radians between the pen and the screen, 0 (flat) ..= pi/2 (upright).
    pub altitude: Option<f32>,
    /// Radians around the screen's normal from +x, 0..2 pi.
    pub azimuth: Option<f32>,
}

/// Where the pointer was and how it touched, at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    /// In canvas points (egui's coordinates).
    pub pos: Pos2,
    /// Seconds on the platform's own monotonic clock.
    pub time: f64,
    /// 0..=1; `None` when the device has no pressure (a mouse, most touchscreens).
    pub pressure: Option<f32>,
    /// A pen barrel's wheel or finger pressure, -1..=1.
    pub tangential_pressure: Option<f32>,
    pub tilt: Tilt,
    /// Degrees of rotation about the pen's own axis, 0..360.
    pub twist: Option<f32>,
    /// The contact's width and height in points.
    pub contact: Option<Vec2>,
}

/// One pointer event from the platform.
#[derive(Clone, Debug, PartialEq)]
pub struct PointerEvent {
    pub source: Source,
    /// The platform's id for this pointer, stable from its `Down` to its `Up`.
    pub id: i64,
    /// The platform's primary pointer of its kind (the first finger, the mouse).
    pub is_primary: bool,
    pub phase: Phase,
    /// The buttons held now, as a bitmask: 1 primary (or the pen's tip), 2 secondary, 4 middle,
    /// 8 back, 16 forward, 32 the pen's eraser.
    pub buttons: u16,
    /// The button that changed for `Down` and `Up` (0 primary, 1 middle, 2 secondary, 3 back,
    /// 4 forward, 5 eraser), as the web numbers them.
    pub button: Option<u8>,
    /// The event happened on the app's canvas (not on other page content or outside the window).
    pub on_canvas: bool,
    /// The event's own sample.
    pub sample: Sample,
    /// Samples the platform joined into this event since the last one, oldest first.
    pub coalesced: Vec<Sample>,
    /// Where the platform expects the pointer next, soonest first.
    pub predicted: Vec<Sample>,
}

impl PointerEvent {
    /// A plain event with no detail beyond position and time, for platforms and tests that have
    /// nothing more.
    pub fn new(source: Source, id: i64, phase: Phase, pos: Pos2, time: f64) -> Self {
        Self {
            source,
            id,
            is_primary: true,
            phase,
            buttons: 0,
            button: None,
            on_canvas: true,
            sample: Sample { pos, time, ..Default::default() },
            coalesced: Vec::new(),
            predicted: Vec::new(),
        }
    }

    /// The pen's tip or its eraser.
    pub fn is_pen(&self) -> bool {
        matches!(self.source, Source::Pen | Source::Eraser)
    }
}

fn clamp_opt(v: Option<f32>, lo: f32, hi: f32) -> Option<f32> {
    v.filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi))
}

impl Sample {
    /// The sample with hostile values made safe; `None` when its position is not usable.
    pub fn sanitized(self) -> Option<Self> {
        let finite = self.pos.is_finite() && self.pos.x.abs() <= MAX_COORD && self.pos.y.abs() <= MAX_COORD;
        if !finite {
            return None;
        }
        let tau = std::f32::consts::TAU;
        Some(Self {
            pos: self.pos,
            time: if self.time.is_finite() { self.time } else { 0.0 },
            pressure: clamp_opt(self.pressure, 0.0, 1.0),
            tangential_pressure: clamp_opt(self.tangential_pressure, -1.0, 1.0),
            tilt: Tilt {
                x: clamp_opt(self.tilt.x, -90.0, 90.0),
                y: clamp_opt(self.tilt.y, -90.0, 90.0),
                altitude: clamp_opt(self.tilt.altitude, 0.0, std::f32::consts::FRAC_PI_2),
                azimuth: self.tilt.azimuth.filter(|a| a.is_finite()).map(|a| a.rem_euclid(tau)),
            },
            twist: self.twist.filter(|t| t.is_finite()).map(|t| t.rem_euclid(360.0)),
            contact: self.contact.filter(|c| c.is_finite()).map(|c| Vec2::new(c.x.clamp(0.0, MAX_CONTACT), c.y.clamp(0.0, MAX_CONTACT))),
        })
    }
}

impl PointerEvent {
    /// The event with hostile values made safe and its samples capped; `None` when its own
    /// position is not usable. Unusable coalesced or predicted samples are left out.
    pub fn sanitized(mut self) -> Option<Self> {
        self.sample = self.sample.sanitized()?;
        self.button = self.button.filter(|b| *b <= 31);
        self.coalesced = self.coalesced.into_iter().filter_map(Sample::sanitized).take(MAX_SAMPLES).collect();
        self.predicted = self.predicted.into_iter().filter_map(Sample::sanitized).take(MAX_PREDICTED).collect();
        Some(self)
    }
}

/// What the platform said about the pointers since the last frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointerFrame {
    pub events: Vec<PointerEvent>,
    /// egui touches (by the id eframe gave them) whose source the platform named. Safari sends
    /// touch events for an Apple Pencil (`touchType: "stylus"`) as well as its pen pointer events,
    /// and eframe hands those on as egui touches.
    pub touch_sources: Vec<(egui::TouchId, Source)>,
    /// Every contact was lost (the window lost the focus, the page was hidden): none of them will
    /// be heard lifted.
    pub lost: bool,
    /// Events left out because the frame was full.
    pub dropped: u32,
}

impl PointerFrame {
    /// Add an event, sanitized; returns whether it was kept.
    pub fn push(&mut self, event: PointerEvent) -> bool {
        let Some(event) = event.sanitized() else {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        };
        let room = if event.phase == Phase::Move { MAX_EVENTS } else { MAX_EVENTS + MAX_STATE_EVENTS };
        if self.events.len() >= room {
            self.dropped = self.dropped.saturating_add(1);
            // A contact's end that doesn't fit must not leave the contact reported down: every
            // contact is let go instead, as when the window loses the focus.
            if matches!(event.phase, Phase::Up | Phase::Cancel) {
                self.lost = true;
            }
            return false;
        }
        self.events.push(event);
        true
    }

    /// Name the source of an egui touch.
    pub fn note_touch_source(&mut self, id: egui::TouchId, source: Source) {
        if self.touch_sources.len() < MAX_TOUCH_SOURCES && !self.touch_sources.iter().any(|(t, _)| *t == id) {
            self.touch_sources.push((id, source));
        }
    }

    /// Nothing happened.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.touch_sources.is_empty() && !self.lost
    }
}

/// A contact that is down now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub source: Source,
    pub id: i64,
    /// Where it went down.
    pub start: Pos2,
    /// Its latest sample.
    pub last: Sample,
    /// It went down on the canvas.
    pub on_canvas: bool,
}

/// The pointers as the platform reports them, followed from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct Pointers {
    contacts: Vec<Contact>,
    /// A single unchorded contact that can still become a short, still tap.
    tool_tap: Option<PointerEvent>,
    tool_tap_release: Option<(Pos2, Pos2)>,
    held_tool_tap_release: Option<(Pos2, Pos2)>,
    /// The pen tip that pressed on the canvas, with every button held before its lift.
    pen_contact: Option<(i64, u16)>,
    /// An eraser press, independent of the contact retained while a barrel button is held.
    eraser_contact: Option<i64>,
    /// The latest hovering or held pointer's source, for tools that change with it.
    latest: Option<(Source, Pos2)>,
    /// This frame's events, kept for tools to read.
    frame: PointerFrame,
    /// A pen hold opened a row's menu: the tip's lift is dropped (`pencil::pen_hold_menu`).
    pub(crate) hold_menu: bool,
    /// [`crate::pointer_touch::defer_pointer_gone_in_hook`]: PointerGone queued for the next frame.
    pub(crate) deferred_pointer_gone: bool,
    /// Features reported by pens or their selected digitizer since the app started.
    pen_caps: PenCaps,
    /// Capabilities confirmed by pointer input, kept separate from a shared digitizer descriptor.
    observed_pen_caps: PenCaps,
    /// The latest pen or eraser event, as the platform reported it, for Preferences' readout.
    pen_reading: Option<PenReading>,
}

/// One pen event as the platform reported it: its source, its raw button bits and its sample.
/// Preferences shows it as it is, so a tester can see what the hardware sends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenReading {
    pub source: Source,
    pub phase: Phase,
    /// The platform's button bits (1 tip, 2 barrel, 4 middle, 32 eraser, as the web numbers them).
    pub buttons: u16,
    pub sample: Sample,
}

impl PenReading {
    /// A tip bit is contact; barrel and eraser bits alone also occur while hovering.
    /// Positive pressure covers platforms that omit the tip bit during an eraser press.
    pub fn touching(&self) -> bool {
        self.buttons & 1 != 0 || (self.buttons != 0 && self.sample.pressure.is_some_and(|p| p > 0.0))
    }
}

/// Features reported by pen input or an explicitly selected digitizer descriptor, named by
/// feature rather than device. A descriptor can cover several compatible pens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenCaps {
    /// A pen reported input or its digitizer was explicitly detected.
    pub pen: bool,
    /// The eraser end, or the button that turns the tip into one.
    pub eraser: bool,
    /// The barrel button (the browser's right button).
    pub barrel: bool,
    /// A second barrel button (the browser's middle button).
    pub side: bool,
    /// The pen moved above the screen without touching it.
    pub hover: bool,
}

impl PenCaps {
    /// Take in what one event says about its pen.
    fn note(&mut self, e: &PointerEvent) {
        if !e.is_pen() {
            return;
        }
        self.pen = true;
        self.eraser |= e.source == Source::Eraser || e.buttons & 32 != 0;
        self.barrel |= e.buttons & 2 != 0;
        self.side |= e.buttons & 4 != 0;
        // A barrel press can be a Down or Move with zero pressure, without tip contact.
        // Pressure can be absent, so retain button-free moves as evidence of hover too.
        self.hover |= matches!(e.phase, Phase::Down | Phase::Move)
            && e.buttons & 1 == 0
            && (e.sample.pressure == Some(0.0) || (e.phase == Phase::Move && e.buttons == 0));
    }
}

impl Pointers {
    /// The contacts down now.
    pub fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    /// A pen tip is on the screen now.
    pub fn pen_down(&self) -> bool {
        self.pen_contact.is_some() || self.contacts.iter().any(|c| c.source == Source::Pen)
    }

    /// The source and position of the latest pointer event, hovering or held.
    pub fn latest(&self) -> Option<(Source, Pos2)> {
        self.latest
    }

    /// This frame's events.
    pub fn frame(&self) -> &PointerFrame {
        &self.frame
    }

    /// Whether this frame is part of a bare tip's press (the tip alone on the canvas: no barrel
    /// button, not the eraser), given the contact whose bare press went on from the last frame,
    /// and that contact if its press goes on after this frame. A press runs from the frame the tip
    /// lands in to the frame that contact lifts or is cancelled in; a press after it in the same
    /// frame counts only if it is bare itself. Read after [`Self::begin_frame`].
    pub fn bare_tip_press(&self, was: Option<i64>) -> (bool, Option<i64>) {
        let (mut now, mut tip) = (was.is_some(), was);
        for e in self.frame.events.iter().filter(|e| e.is_pen()) {
            let mine = tip == Some(e.id);
            match e.phase {
                Phase::Down if e.source == Source::Pen && e.button == Some(0) && e.buttons == 1 && e.on_canvas => {
                    (now, tip) = (true, Some(e.id));
                }
                // The tip's own lift, as begin_frame ends the pen's contact: a barrel button let go
                // while the tip stays down doesn't end it.
                Phase::Cancel if mine => tip = None,
                Phase::Up if mine && e.button == Some(0) => tip = None,
                Phase::Down | Phase::Up | Phase::Move if mine && e.buttons & 1 == 0 => tip = None,
                _ => {}
            }
        }
        (now, tip.filter(|id| self.pen_contact.is_some_and(|(c, _)| c == *id)))
    }

    /// Features reported by pens or their selected digitizer since the app started.
    pub fn pen_caps(&self) -> PenCaps {
        self.pen_caps
    }

    /// Capabilities confirmed by pointer input, for automatic input jobs.
    pub fn observed_pen_caps(&self) -> PenCaps {
        self.observed_pen_caps
    }

    /// Add descriptor capabilities without inventing a pointer event or a hover reading.
    pub fn note_pen_descriptor(&mut self, barrel: bool, side: bool, eraser: bool) {
        self.pen_caps.pen = true;
        self.pen_caps.barrel |= barrel;
        self.pen_caps.side |= side;
        self.pen_caps.eraser |= eraser;
    }

    /// The latest pen or eraser event, as the platform reported it.
    pub fn pen_reading(&self) -> Option<PenReading> {
        self.pen_reading
    }

    /// How many fingers are on the screen now.
    pub fn fingers_down(&self) -> usize {
        self.contacts.iter().filter(|c| c.source == Source::Touch).count()
    }

    /// This frame's short, still pen or finger tap, matched to the viewport click separately.
    pub(crate) fn tool_tap(&self, could_click: bool) -> Option<(Pos2, Pos2)> {
        self.tool_tap_release.filter(|_| could_click)
    }

    /// Keep a tool's tap with a click held after typing, including a filtered finger click.
    pub(crate) fn hold_tool_tap(&mut self, held: bool) {
        if held {
            self.held_tool_tap_release = self.tool_tap_release.take().or(self.held_tool_tap_release);
        } else {
            self.tool_tap_release = self.tool_tap_release.or(self.held_tool_tap_release.take());
        }
    }

    pub(crate) fn has_held_tool_tap(&self) -> bool {
        self.held_tool_tap_release.is_some()
    }

    /// Identify mirrored pen touches before window recovery reads their duplicate presses.
    /// Use the same contact matching as source filtering, without advancing the frame.
    pub fn pen_touch_ids(&self, frame: &PointerFrame, events: &[Event]) -> Vec<egui::TouchId> {
        let mut eraser_contact = self.eraser_contact;
        stylus_touches(&self.contacts, self.pen_contact.map(|(id, _)| id), &mut eraser_contact, frame, events)
    }

    /// Take in a frame's pointer events and work out what Pencil mode and the click logic need
    /// to know about this frame's taps. `events` is egui's input for the frame so far: a pen's
    /// lift is matched to the primary release eframe made for it.
    pub fn begin_frame(&mut self, frame: PointerFrame, events: &[Event]) -> PlatformTaps {
        self.tool_tap_release = None;
        let mut active: Vec<_> = self.contacts.iter().map(|c| (c.source, c.id)).collect();
        for event in &frame.events {
            if matches!(event.phase, Phase::Down | Phase::Cancel) {
                self.tool_tap_release = None;
                self.held_tool_tap_release = None;
            }
            if event.phase == Phase::Down {
                self.tool_tap = (active.is_empty()
                    && self.tool_tap.is_none()
                    && matches!(event.source, Source::Pen | Source::Touch)
                    && event.on_canvas
                    && event.is_primary
                    && (event.source == Source::Touch || (event.button == Some(0) && event.buttons == 1)))
                    .then(|| event.clone());
                active.push((event.source, event.id));
            } else if let Some(start) = &self.tool_tap
                && start.id == event.id
                && (start.source == event.source || (start.source == Source::Pen && event.source == Source::Eraser))
            {
                let elapsed = event.sample.time - start.sample.time;
                if event.phase == Phase::Up
                    && event.source != Source::Eraser
                    && event.on_canvas
                    && (0.0..=0.4).contains(&elapsed)
                    && event.buttons == 0
                {
                    self.tool_tap_release = Some((start.sample.pos, event.sample.pos));
                }
                if !event.on_canvas
                    || event.source == Source::Eraser
                    || elapsed > 0.4
                    || event.buttons & !1 != 0
                    || matches!(event.phase, Phase::Up | Phase::Cancel | Phase::Leave)
                {
                    self.tool_tap = None;
                }
            }
            if event.phase == Phase::Cancel || (event.phase == Phase::Up && (event.buttons == 0 || event.source == Source::Touch)) {
                active.retain(|key| *key != (event.source, event.id));
            }
        }
        if frame.lost || frame.dropped != 0 {
            self.tool_tap = None;
            self.tool_tap_release = None;
            self.held_tool_tap_release = None;
        }
        let mut taps = PlatformTaps {
            stylus: stylus_touches(&self.contacts, self.pen_contact.map(|(id, _)| id), &mut self.eraser_contact, &frame, events),
            ..Default::default()
        };
        let mut pen_lift = None;
        let mut pen_seen = false;
        for e in &frame.events {
            self.pen_caps.note(e);
            self.observed_pen_caps.note(e);
            if e.is_pen() {
                self.pen_reading = Some(PenReading { source: e.source, phase: e.phase, buttons: e.buttons, sample: e.sample });
            }
            let pos = e.sample.pos;
            if e.phase != Phase::Leave {
                self.latest = Some((e.source, pos));
            }
            if let Some((id, held)) = &mut self.pen_contact
                && e.is_pen()
                && *id == e.id
            {
                *held |= e.buttons;
            }
            pen_seen |= e.source == Source::Pen && e.phase == Phase::Down && e.button == Some(0) && e.on_canvas;
            match e.phase {
                Phase::Down => {
                    if e.source == Source::Touch && e.on_canvas {
                        taps.finger_down = Some(pos);
                    }
                    if e.source == Source::Pen && e.button == Some(0) && e.on_canvas && self.pen_contact.is_none() {
                        self.pen_contact = Some((e.id, e.buttons));
                        taps.pen_press = Some(pos);
                    }
                    let first_press = !self.contacts.iter().any(|c| same(c, e));
                    if first_press && self.contacts.len() < MAX_CONTACTS {
                        self.contacts.push(Contact { source: e.source, id: e.id, start: pos, last: e.sample, on_canvas: e.on_canvas });
                    }
                }
                Phase::Move => {
                    if let Some(c) = self.contacts.iter_mut().find(|c| same(c, e)) {
                        c.last = e.sample;
                    }
                    // The tip lifted while a barrel button stays held: browsers report a change
                    // within a chord as a move.
                    if e.is_pen() && self.pen_contact.is_some_and(|(id, _)| id == e.id) && e.buttons & 1 == 0 {
                        let bare_tip = self.pen_contact.is_some_and(|(_, held)| held == 1);
                        self.pen_contact = None;
                        pen_lift = bare_tip.then_some(pos);
                    }
                }
                Phase::Up => {
                    if e.is_pen() && self.pen_contact.is_some_and(|(id, _)| id == e.id) && (e.button == Some(0) || e.buttons & 1 == 0) {
                        let bare_tip = self.pen_contact.is_some_and(|(_, held)| held == 1);
                        self.pen_contact = None;
                        pen_lift = bare_tip.then_some(pos);
                    }
                    // A mouse or pen lets go of one button of several: the contact stays while any is held.
                    if e.buttons == 0 || e.source == Source::Touch {
                        self.contacts.retain(|c| !same(c, e));
                    }
                }
                Phase::Cancel => {
                    if e.is_pen() && self.pen_contact.is_some_and(|(id, _)| id == e.id) {
                        self.pen_contact = None;
                        pen_lift = None;
                    }
                    self.contacts.retain(|c| !same(c, e));
                }
                Phase::Enter | Phase::Leave => {}
            }
        }
        // After the events, so a press heard before the loss can't bring its contact back.
        if frame.lost {
            self.contacts.clear();
            self.pen_contact = None;
            pen_lift = None;
            pen_seen = false;
            taps.pen_press = None;
            taps.lost = true;
        }
        taps.pen_release = pen_lift.and_then(|at| matched_release(at, events));
        taps.pen_down = self.pen_contact.is_some() || pen_seen;
        self.frame = frame;
        taps
    }
}

/// Keep a pen's mirrored touches with their contact even when the platform leaves the
/// touch source unnamed. A touch starts at the contact's position; an explicitly named
/// finger stays a finger. Include this frame's contact samples before its lift is applied,
/// since a quick contact's touchstart and pen lift can arrive in one frame.
fn stylus_touches(
    contacts: &[Contact],
    tip_contact: Option<i64>,
    eraser_contact: &mut Option<i64>,
    frame: &PointerFrame,
    events: &[Event],
) -> Vec<egui::TouchId> {
    let mut stylus: Vec<_> =
        frame.touch_sources.iter().filter(|(_, s)| matches!(s, Source::Pen | Source::Eraser)).take(MAX_TOUCH_SOURCES).map(|(id, _)| *id).collect();
    if frame.lost {
        *eraser_contact = None;
        return stylus;
    }
    for e in frame.events.iter().filter(|e| e.is_pen()) {
        if e.on_canvas && matches!(e.phase, Phase::Down | Phase::Move) && e.buttons & 32 != 0 {
            *eraser_contact = Some(e.id);
        } else if *eraser_contact == Some(e.id) && (e.buttons & 32 == 0 || e.phase == Phase::Cancel) {
            *eraser_contact = None;
        }
    }
    for (id, pos) in events
        .iter()
        .filter_map(|e| match e {
            Event::Touch { id, phase: egui::TouchPhase::Start, pos, .. } => Some((*id, *pos)),
            _ => None,
        })
        .take(MAX_TOUCH_SOURCES)
    {
        if stylus.len() >= MAX_TOUCH_SOURCES {
            break;
        }
        if stylus.contains(&id) || frame.touch_sources.iter().any(|(t, source)| *t == id && *source != Source::Unknown) {
            continue;
        }
        // Touch client coordinates are integers; pointer coordinates keep their fractions.
        // Allow that conversion on each axis, without using the pen click's wider drift.
        let at = |pen: Pos2| pen.is_finite() && pos.is_finite() && (pen.x - pos.x).abs() < 1.0 && (pen.y - pos.y).abs() < 1.0;
        let held = contacts.iter().any(|c| {
            matches!(c.source, Source::Pen | Source::Eraser)
                && (tip_contact == Some(c.id) || *eraser_contact == Some(c.id))
                && c.on_canvas
                && at(c.start)
        });
        let pressed =
            frame.events.iter().any(|e| e.is_pen() && e.on_canvas && e.phase == Phase::Down && e.buttons & (1 | 32) != 0 && at(e.sample.pos));
        if held || pressed {
            stylus.push(id);
        }
    }
    stylus
}

/// Whether a contact and an event are the same pointer: the same id from the same kind of device
/// (a pen's tip and its eraser button are one pen).
fn same(c: &Contact, e: &PointerEvent) -> bool {
    let kind = |s: Source| if matches!(s, Source::Eraser) { Source::Pen } else { s };
    c.id == e.id && kind(c.source) == kind(e.source)
}

/// The frame's last primary release near the pen's lift at `at`: that release is the pen's.
/// Safari reports an Apple Pencil's lift twice (`pointerup` and `touchend`), a few points
/// apart, and eframe makes a release of each.
fn matched_release(at: Pos2, events: &[Event]) -> Option<Pos2> {
    events.iter().rev().find_map(|event| match event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } if is_pen_release(Some(at), *pos) => {
            Some(*pos)
        }
        _ => None,
    })
}

