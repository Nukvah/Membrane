//! The swarm view (peers around you in 3D, pieces flying both ways) on an iced Canvas, to see
//! how far iced's CPU renderer goes for custom, animated drawing. Placeholder peers only.
//!
//! Prints frame statistics every 5 s. MEMBRANE_PROTO_SECONDS=N quits after N seconds;
//! MEMBRANE_PROTO_FPS sets the animation rate (default 60).

use std::cell::{Cell, RefCell};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use iced::alignment::Vertical;
use iced::mouse;
use iced::widget::canvas::{self, Cache, Event, Frame, Geometry, Path, Stroke, Text};
use iced::widget::text::{Alignment, Shaping};
use iced::widget::{button, column, container, pin, row, stack, text};
use iced::{Background, Border, Color, Element, Fill, Font, Point, Rectangle, Renderer, Size, Subscription, Task, Theme};

const MONO: Font = Font::with_name("Roboto Mono");

fn hex(h: u32, a: f32) -> Color {
    let c = Color::from_rgb8((h >> 16) as u8, (h >> 8) as u8, h as u8);
    Color { a, ..c }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + self.next() * (b - a)
    }
}

struct Peer {
    id: String,
    ip: String,
    client: &'static str,
    theta: f32,
    phi: f32,
    radius: f32,
    phase: f32,
    activity: f32,
    timer: f32,
    download: f32,
    upload: f32,
    latency: u32,
    received: u32,
    sent: u32,
    // Projected each tick.
    sx: f32,
    sy: f32,
    scale: f32,
    depth: f32,
}

struct Particle {
    peer: usize,
    download: bool,
    progress: f32,
    speed: f32,
    size: f32,
    brightness: f32,
}

struct Stats {
    started: Instant,
    window: Instant,
    draws: u32,
    ticks: u32,
    draw_times: Vec<f32>,
    intervals: Vec<f32>,
    last_draw: Option<Instant>,
}

struct App {
    rng: Rng,
    peers: Vec<Peer>,
    particles: Vec<Particle>,
    stars: Vec<(f32, f32, f32, f32)>,
    yaw: f32,
    pitch: f32,
    paused: bool,
    selected: Option<usize>,
    elapsed: f32,
    last_tick: Option<Instant>,
    size: Size,
    background: Cache,
    vignette: RefCell<iced::widget::image::Handle>,
    stats: RefCell<Stats>,
    draw_count: Cell<u32>,
}

#[derive(Debug, Clone)]
enum Message {
    Tick(Instant),
    Rotate(f32, f32),
    Pick(Point),
    Pause,
    Regenerate,
    Resized(Size),
}

const CLIENTS: [&str; 4] = ["Moonforge", "Starfall", "Mirelle", "Lantern"];

impl App {
    fn new() -> Self {
        let now = Instant::now();
        let mut app = App {
            rng: Rng(0x9E37_79B9_7F4A_7C15),
            peers: Vec::new(),
            particles: Vec::new(),
            stars: Vec::new(),
            yaw: 0.25,
            pitch: -0.2,
            paused: false,
            selected: None,
            elapsed: 0.0,
            last_tick: None,
            size: window_size(),
            background: Cache::new(),
            vignette: RefCell::new(vignette(window_size())),
            stats: RefCell::new(Stats {
                started: now,
                window: now,
                draws: 0,
                ticks: 0,
                draw_times: Vec::new(),
                intervals: Vec::new(),
                last_draw: None,
            }),
            draw_count: Cell::new(0),
        };
        app.create_stars();
        app.create_peers(36);
        app
    }

    fn create_stars(&mut self) {
        let (w, h) = (self.size.width, self.size.height);
        self.stars = (0..220)
            .map(|_| (self.rng.next() * w, self.rng.next() * h, self.rng.range(0.025, 0.12), self.rng.range(0.3, 1.0)))
            .collect();
        self.background.clear();
    }

    fn create_peers(&mut self, count: usize) {
        self.particles.clear();
        self.selected = None;
        let max_r = self.size.width.min(self.size.height) * 0.39;
        self.peers = (0..count)
            .map(|i| Peer {
                id: format!("peer-{:03}", i + 1),
                // TEST-NET addresses reserved for documentation.
                ip: format!("192.0.2.{}", i + 1),
                client: CLIENTS[(self.rng.next() * 4.0) as usize % 4],
                theta: self.rng.range(0.0, TAU),
                phi: self.rng.range(-1.0, 1.0).acos(),
                radius: self.rng.range(125.0, max_r.max(126.0)),
                phase: self.rng.range(0.0, 10.0),
                activity: self.rng.range(0.2, 1.0),
                timer: self.rng.range(100.0, 1600.0),
                download: self.rng.range(0.05, 3.5),
                upload: self.rng.range(0.01, 1.2),
                latency: self.rng.range(15.0, 130.0) as u32,
                received: 0,
                sent: 0,
                sx: 0.0,
                sy: 0.0,
                scale: 1.0,
                depth: 0.0,
            })
            .collect();
        self.project();
    }

    fn project(&mut self) {
        let (cy, sy, cp, sp) = (self.yaw.cos(), self.yaw.sin(), self.pitch.cos(), self.pitch.sin());
        let (cx, cyy) = (self.size.width / 2.0, self.size.height / 2.0);
        for p in &mut self.peers {
            let wobble = (self.elapsed * 0.0006 + p.phase).sin() * 3.0;
            let k = 1.0 + wobble / p.radius;
            let x = p.phi.sin() * p.theta.cos() * p.radius * k;
            let y = p.phi.cos() * p.radius * k;
            let z = p.phi.sin() * p.theta.sin() * p.radius * k;
            let x1 = x * cy - z * sy;
            let z1 = x * sy + z * cy;
            let y2 = y * cp - z1 * sp;
            let z2 = y * sp + z1 * cp;
            let scale = 1000.0 / (1000.0 + z2 + 500.0);
            p.sx = cx + x1 * scale;
            p.sy = cyy + y2 * scale;
            p.scale = scale;
            p.depth = z2;
        }
    }

    fn step(&mut self, dt: f32) {
        self.elapsed += dt;
        for i in 0..self.peers.len() {
            let fire = {
                let p = &mut self.peers[i];
                p.phase += dt * 0.0002;
                p.theta += p.phase.sin() * 0.00008;
                p.timer -= dt;
                p.timer <= 0.0
            };
            let (r1, r2, r3) = (self.rng.range(-0.06, 0.06), self.rng.range(-0.025, 0.025), self.rng.next());
            let p = &mut self.peers[i];
            p.download = (p.download + r1).max(0.01);
            p.upload = (p.upload + r2).max(0.01);
            if fire {
                p.timer = self.rng.range(450.0, 1800.0);
                if r3 < self.peers[i].activity {
                    let particle = Particle {
                        peer: i,
                        download: self.rng.next() > 0.5,
                        progress: 0.0,
                        speed: self.rng.range(0.0003, 0.00065),
                        size: self.rng.range(1.3, 2.1),
                        brightness: self.rng.range(0.6, 1.0),
                    };
                    self.particles.push(particle);
                }
            }
        }
        for part in &mut self.particles {
            part.progress += part.speed * dt;
        }
        let peers = &mut self.peers;
        self.particles.retain(|part| {
            if part.progress >= 1.0 {
                if part.download {
                    peers[part.peer].received += 1;
                } else {
                    peers[part.peer].sent += 1;
                }
                false
            } else {
                true
            }
        });
        self.project();
    }

    fn report(&self, now: Instant) {
        let mut s = self.stats.borrow_mut();
        s.ticks += 1;
        let span = now.duration_since(s.window).as_secs_f32();
        if span < 5.0 {
            return;
        }
        let draws = self.draw_count.replace(0);
        let mut d = std::mem::take(&mut s.draw_times);
        let mut iv = std::mem::take(&mut s.intervals);
        d.sort_by(f32::total_cmp);
        iv.sort_by(f32::total_cmp);
        let pct = |v: &Vec<f32>, q: f32| if v.is_empty() { 0.0 } else { v[((v.len() - 1) as f32 * q) as usize] };
        let avg = |v: &Vec<f32>| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
        println!(
            "t={:>4.0}s  frames/s {:>5.1}  ticks/s {:>5.1}  build ms avg {:.2} p95 {:.2} max {:.2}  frame gap ms p50 {:.1} p95 {:.1} max {:.1}  particles {}",
            now.duration_since(s.started).as_secs_f32(),
            draws as f32 / span,
            s.ticks as f32 / span,
            avg(&d),
            pct(&d, 0.95),
            d.last().copied().unwrap_or(0.0),
            pct(&iv, 0.5),
            pct(&iv, 0.95),
            iv.last().copied().unwrap_or(0.0),
            self.particles.len(),
        );
        s.window = now;
        s.ticks = 0;
        s.draws = draws;
    }
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Tick(now) => {
            let dt = app.last_tick.map_or(16.0, |t| (now - t).as_secs_f32() * 1000.0).min(50.0);
            app.last_tick = Some(now);
            if !app.paused {
                app.step(dt);
            }
            app.report(now);
            if let Some(limit) = std::env::var("MEMBRANE_PROTO_SECONDS").ok().and_then(|s| s.parse::<f32>().ok())
                && app.stats.borrow().started.elapsed().as_secs_f32() >= limit
            {
                return iced::exit();
            }
        }
        Message::Rotate(dx, dy) => {
            app.yaw += dx * 0.006;
            app.pitch = (app.pitch + dy * 0.006).clamp(-1.45, 1.45);
            app.project();
        }
        Message::Pick(at) => {
            app.selected = app
                .peers
                .iter()
                .enumerate()
                .map(|(i, p)| (i, (p.sx - at.x).hypot(p.sy - at.y)))
                .filter(|&(_, d)| d < 22.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
        }
        Message::Pause => app.paused = !app.paused,
        Message::Regenerate => {
            app.yaw = 0.25;
            app.pitch = -0.2;
            app.create_peers(36);
        }
        Message::Resized(size) => {
            if size != app.size {
                app.size = size;
                app.vignette.replace(vignette(size));
                app.create_stars();
                app.project();
            }
        }
    }
    Task::none()
}

/// Ticks from a plain thread: `std::thread::sleep` uses high-resolution timers on Windows,
/// so the animation runs at an even rate like requestAnimationFrame.
fn ticks() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(1, async |tx| {
        let fps: f64 = std::env::var("MEMBRANE_PROTO_FPS").ok().and_then(|s| s.parse().ok()).unwrap_or(60.0);
        std::thread::spawn(move || {
            let mut tx = tx;
            let step = Duration::from_secs_f64(1.0 / fps);
            let mut next = Instant::now();
            loop {
                next += step;
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                } else {
                    next = now;
                }
                match tx.try_send(Message::Tick(Instant::now())) {
                    Ok(()) => {}
                    Err(e) if e.is_disconnected() => break,
                    // The UI is behind: drop this tick rather than queue it.
                    Err(_) => {}
                }
            }
        });
        std::future::pending::<()>().await;
    })
}

fn subscription(_: &App) -> Subscription<Message> {
    Subscription::batch([
        Subscription::run(ticks),
        iced::window::resize_events().map(|(_, s)| Message::Resized(s)),
    ])
}

#[derive(Default)]
struct Drag {
    from: Option<Point>,
    last: Point,
    moved: bool,
}

struct Scene<'a>(&'a App);

/// The background with its soft glow in the middle, as pixels.
fn vignette(size: Size) -> iced::widget::image::Handle {
    let (w, h) = (size.width.max(1.0) as u32, size.height.max(1.0) as u32);
    let (cx, cy, max) = (w as f32 / 2.0, h as f32 / 2.0, w.max(h) as f32 * 0.58);
    let base = [0x03 as f32, 0x06 as f32, 0x09 as f32];
    let glow = [0x10 as f32, 0x20 as f32, 0x1E as f32];
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = ((x as f32 - cx).hypot(y as f32 - cy) / max).min(1.0);
            // 0x20 alpha at the centre, 0x09 at 60 %, none at the edge (as in the HTML).
            let a = if t < 0.6 { 0.125 - (0.125 - 0.035) * t / 0.6 } else { 0.035 * (1.0 - (t - 0.6) / 0.4) };
            // A little noise hides the 8-bit steps (banding) in so faint a gradient.
            let n = (((x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 1000) as f32 / 1000.0) - 0.5;
            for c in 0..3 {
                px.push((base[c] + (glow[c] - base[c]) * a + n).round().clamp(0.0, 255.0) as u8);
            }
            px.push(255);
        }
    }
    iced::widget::image::Handle::from_rgba(w, h, px)
}

fn circle(frame: &mut Frame, at: Point, r: f32, color: Color) {
    frame.fill(&Path::circle(at, r), color);
}

/// Glow without blur: a few see-through circles under the dot.
fn glow(frame: &mut Frame, at: Point, r: f32, color: Color, alpha: f32) {
    for (k, a) in [(3.2, 0.06), (2.2, 0.10), (1.5, 0.16)] {
        circle(frame, at, r * k, Color { a: a * alpha, ..color });
    }
    circle(frame, at, r, Color { a: alpha, ..color });
}

fn label(frame: &mut Frame, content: String, at: Point, size: f32, color: Color) {
    frame.fill_text(Text {
        content,
        position: at,
        color,
        size: size.into(),
        font: MONO,
        align_x: Alignment::Center,
        align_y: Vertical::Center,
        shaping: Shaping::Advanced,
        ..Text::default()
    });
}

impl canvas::Program<Message> for Scene<'_> {
    type State = Drag;

    fn update(&self, drag: &mut Drag, event: &Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<Message>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                *drag = Drag { from: Some(p), last: p, moved: false };
                Some(canvas::Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                drag.from?;
                let p = *position - (bounds.position() - Point::ORIGIN);
                let (dx, dy) = (p.x - drag.last.x, p.y - drag.last.y);
                drag.last = p;
                if (p.x - drag.from?.x).abs() > 3.0 || (p.y - drag.from?.y).abs() > 3.0 {
                    drag.moved = true;
                }
                Some(canvas::Action::publish(Message::Rotate(dx, dy)))
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let from = drag.from.take()?;
                (!drag.moved).then(|| canvas::Action::publish(Message::Pick(from)))
            }
            _ => None,
        }
    }

    fn mouse_interaction(&self, drag: &Drag, _: Rectangle, _: mouse::Cursor) -> mouse::Interaction {
        if drag.from.is_some() { mouse::Interaction::Grabbing } else { mouse::Interaction::Grab }
    }

    fn draw(&self, _: &Drag, renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let started = Instant::now();
        let app = self.0;
        let (w, h) = (bounds.width, bounds.height);
        let center = Point::new(w / 2.0, h / 2.0);

        // Drawn once and kept: background, vignette, stars.
        let background = app.background.draw(renderer, bounds.size(), |frame| {
            for &(x, y, a, s) in &app.stars {
                frame.fill_rectangle(Point::new(x, y), Size::new(s, s), Color { a, ..hex(0x6F9992, 1.0) });
            }
        });

        let mut frame = Frame::new(renderer, bounds.size());
        let mut order: Vec<usize> = (0..app.peers.len()).collect();
        order.sort_by(|&a, &b| app.peers[a].depth.total_cmp(&app.peers[b].depth));

        for &i in &order {
            let p = &app.peers[i];
            let alpha = (0.15 - p.depth / 5000.0).max(0.025);
            frame.stroke(
                &Path::line(center, Point::new(p.sx, p.sy)),
                Stroke::default().with_color(Color { a: alpha, ..hex(0x579BB1, 1.0) }).with_width(0.7 * p.scale),
            );
        }

        for part in &app.particles {
            let p = &app.peers[part.peer];
            let peer = Point::new(p.sx, p.sy);
            let (a, b) = if part.download { (peer, center) } else { (center, peer) };
            let at = Point::new(a.x + (b.x - a.x) * part.progress, a.y + (b.y - a.y) * part.progress);
            let color = if part.download { hex(0x8DAEFF, 1.0) } else { hex(0x75D9BD, 1.0) };
            glow(&mut frame, at, part.size, color, part.brightness);
        }

        for &i in &order {
            let p = &app.peers[i];
            let at = Point::new(p.sx, p.sy);
            let alpha = (1.0 - p.depth / 1000.0).clamp(0.2, 1.0);
            glow(&mut frame, at, (2.8 * p.scale).max(1.2), hex(0x65A6C1, 1.0), alpha);
            if app.selected == Some(i) {
                frame.stroke(&Path::circle(at, 10.0 * p.scale), Stroke::default().with_color(hex(0x83E9CC, alpha)).with_width(0.8));
            }
            if p.scale >= 0.48 && std::env::var_os("SWARM_NO_LABELS").is_none() {
                let a = (1.0 - p.depth / 1100.0).clamp(0.25, 1.0);
                let s = p.scale;
                label(&mut frame, p.ip.clone(), Point::new(at.x, at.y - 16.0 * s), (9.0 * s).max(7.0), hex(0xA1C8C8, a));
                label(&mut frame, format!("↓ {:.2} MB/s", p.download), Point::new(at.x, at.y - 5.0 * s), (7.5 * s).max(6.0), hex(0x8DAEFF, a));
                label(&mut frame, format!("↑ {:.2} MB/s", p.upload), Point::new(at.x, at.y + 5.0 * s), (7.5 * s).max(6.0), hex(0x75D9BD, a));
                label(&mut frame, format!("↓{} / ↑{} PIECES", p.received, p.sent), Point::new(at.x, at.y + 16.0 * s), (7.0 * s).max(6.0), hex(0x647D80, a));
            }
        }

        // You, in the middle.
        let pulse = 1.0 + (app.elapsed * 0.002).sin() * 0.14;
        for i in (1..=8).rev() {
            let t = i as f32 / 8.0;
            circle(&mut frame, center, 75.0 * t, hex(0x83E9CC, 0.012 * (1.0 - t)));
        }
        glow(&mut frame, center, 6.0 * pulse, hex(0x83E9CC, 1.0), 1.0);
        frame.stroke(&Path::circle(center, 18.0 * pulse), Stroke::default().with_color(hex(0x83E9CC, 0.25)).with_width(1.0));
        label(&mut frame, "YOU".into(), Point::new(center.x, center.y + 32.0), 9.0, hex(0x83E9CC, 1.0));

        let geometry = frame.into_geometry();
        let now = Instant::now();
        let mut s = app.stats.borrow_mut();
        s.draw_times.push((now - started).as_secs_f32() * 1000.0);
        if let Some(last) = s.last_draw.replace(now) {
            s.intervals.push((now - last).as_secs_f32() * 1000.0);
        }
        app.draw_count.set(app.draw_count.get() + 1);
        vec![background, geometry]
    }
}

fn mono(s: impl text::IntoFragment<'static>, size: f32, color: u32) -> iced::widget::Text<'static> {
    text(s).font(MONO).size(size).color(hex(color, 1.0))
}

fn hud_button(label: &'static str, message: Message) -> Element<'static, Message> {
    button(mono(label, 9.0, 0x759B91))
        .padding([8, 12])
        .on_press(message)
        .style(|_, status| button::Style {
            background: Some(Background::Color(hex(0x071014, 1.0))),
            border: Border {
                color: if matches!(status, button::Status::Hovered) { hex(0x69D9BE, 1.0) } else { hex(0x203B38, 1.0) },
                width: 1.0,
                radius: 0.0.into(),
            },
            text_color: hex(0x759B91, 1.0),
            ..button::Style::default()
        })
        .into()
}

fn view(app: &App) -> Element<'_, Message> {
    let scene = canvas::Canvas::new(Scene(app)).width(Fill).height(Fill);
    let active = app.peers.len();

    let top = row![
        column![mono("SWARM", 11.0, 0x83D9C2), mono("THE DARK FOREST / LOCAL VIEW", 9.0, 0x52666A)].spacing(8),
        iced::widget::space::horizontal(),
        column![mono(active.to_string(), 24.0, 0x83D9C2), mono("CONNECTED PEERS", 9.0, 0x53676B)].align_x(iced::Right).spacing(5),
    ]
    .padding([24, 27]);
    let bottom = row![
        column![
            row![hud_button(if app.paused { "RESUME" } else { "PAUSE" }, Message::Pause), hud_button("REGENERATE", Message::Regenerate)].spacing(7),
            row![mono("●", 9.0, 0x83E9CC), mono(" OBSERVING LOCAL SWARM", 9.0, 0x52666A)],
        ]
        .spacing(14),
        iced::widget::space::horizontal(),
        mono("DRAG TO ROTATE · CLICK PEER TO INSPECT", 9.0, 0x405458),
    ]
    .align_y(iced::Bottom)
    .padding([22, 27]);
    let hud = column![top, iced::widget::space::vertical(), bottom];

    // The radial gradient is a picture made once per window size, under the Canvas: the Canvas
    // only has linear gradients, and big see-through circles cost too much per frame on the CPU.
    let backdrop = iced::widget::image(app.vignette.borrow().clone()).width(Fill).height(Fill).content_fit(iced::ContentFit::Fill);
    let mut layers = stack![backdrop, scene, hud];
    if let Some(p) = app.selected.map(|i| &app.peers[i]) {
        let line = |k: &'static str, v: String| row![mono(k, 11.0, 0x718589), iced::widget::space::horizontal(), mono(v, 11.0, 0xC4D9D4)];
        let panel = container(
            column![
                mono(p.id.clone(), 12.0, 0x83E9CC),
                line("IP ADDRESS", p.ip.clone()),
                line("CONNECTION", "CONNECTED".into()),
                line("CLIENT", p.client.into()),
                line("DOWNLOAD", format!("{:.2} MB/s", p.download)),
                line("UPLOAD", format!("{:.2} MB/s", p.upload)),
                line("PIECES RECEIVED", p.received.to_string()),
                line("PIECES SENT", p.sent.to_string()),
                line("LATENCY", format!("{} ms", p.latency)),
                mono("LOCAL OBSERVATION ONLY", 9.0, 0x577B72),
            ]
            .spacing(9),
        )
        .width(235)
        .padding(16)
        .style(|_| container::Style {
            background: Some(Background::Color(Color { a: 0.96, ..hex(0x050D11, 1.0) })),
            border: Border { color: hex(0x31554E, 1.0), width: 1.0, radius: 0.0.into() },
            ..container::Style::default()
        });
        let x = (p.sx + 20.0).min(app.size.width - 245.0).max(8.0);
        let y = (p.sy + 20.0).min(app.size.height - 290.0).max(8.0);
        layers = layers.push(pin(panel).x(x).y(y));
    }
    layers.into()
}

/// MEMBRANE_PROTO_SIZE=WIDTHxHEIGHT (logical pixels), default 1280x800.
fn window_size() -> Size {
    std::env::var("MEMBRANE_PROTO_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some(Size::new(w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or(Size::new(1280.0, 800.0))
}

fn main() -> iced::Result {
    iced::application(App::new, update, view)
        .title("Membrane swarm view (iced prototype)")
        .subscription(subscription)
        .font(include_bytes!("../../../fonts/RobotoMono-Regular.ttf").as_slice())
        .window_size(window_size())
        .theme(|_: &App| Theme::Dark)
        .run()
}
