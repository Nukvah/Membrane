include!("../../data.rs");

use iced::widget::{Id, column, container, operation, progress_bar, row, scrollable, space, text};
use iced::{Background, Border, Color, Element, Font, Length, Subscription, Task, Theme, font};

const LIST: &str = "torrents";

const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
const BG: Color = rgb(0x0B0B0C);
const SURFACE: Color = rgb(0x111113);
const FIELD: Color = rgb(0x1E1E21);
const INK: Color = rgb(0xECECEF);
const DIM: Color = rgb(0xA3A3AC);
const FAINT: Color = rgb(0x8C8C95);
const LINE: Color = rgb(0x232326);
const ACCENT: Color = rgb(0x5B8CF0);
const GREEN: Color = rgb(0x4CC27E);
const DANGER: Color = rgb(0xF59A8F);
const TRACK: Color = rgb(0x26262A);

const FUNNEL: Font = Font::with_name("Funnel Sans");
const MEDIUM: Font = Font { weight: font::Weight::Medium, ..FUNNEL };
const SEMIBOLD: Font = Font { weight: font::Weight::Semibold, ..FUNNEL };

struct App {
    torrents: Vec<PTorrent>,
    files: Vec<(String, String)>,
    y: f32,
    dir: f32,
}

#[derive(Debug, Clone)]
enum Message {
    Frame,
}

fn boot() -> App {
    App { torrents: placeholder_torrents(), files: placeholder_files(), y: 0.0, dir: 1.0 }
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Frame => {
            // 61 rows of 58 px in a list about 750 px high.
            let max = 61.0 * 58.0 - 700.0;
            app.y = (app.y + app.dir * 12.0).clamp(0.0, max);
            if app.y <= 0.0 || app.y >= max {
                app.dir = -app.dir;
            }
            operation::scroll_to(Id::new(LIST), operation::AbsoluteOffset { x: None, y: Some(app.y) })
        }
    }
}

fn subscription(_: &App) -> Subscription<Message> {
    if scroll_mode() { iced::window::frames().map(|_| Message::Frame) } else { Subscription::none() }
}

fn fill(c: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: Border { radius: radius.into(), ..Border::default() },
        ..container::Style::default()
    }
}

fn hline<'a>() -> Element<'a, Message> {
    container(space()).width(Length::Fill).height(1).style(fill(LINE, 0.0)).into()
}
fn vline<'a>() -> Element<'a, Message> {
    container(space()).width(1).height(Length::Fill).style(fill(LINE, 0.0)).into()
}

/// Placeholder icon: a rounded square with a dot.
fn place_icon<'a>(folder: bool) -> Element<'a, Message> {
    let (w, h, r, c) = if folder { (16, 12, 2.0, rgb(0xE9B949)) } else { (10, 10, 5.0, rgb(0xC084FC)) };
    container(container(space()).width(w).height(h).style(fill(c, r)))
        .center(28)
        .style(fill(FIELD, 6.0))
        .into()
}

fn side_row<'a>(label: &'a str, count: &'a str, active: bool) -> Element<'a, Message> {
    let mark = container(space()).width(12).height(12).style(|_: &Theme| container::Style {
        border: Border { color: DIM, width: 1.5, radius: 3.0.into() },
        ..container::Style::default()
    });
    let r = row![mark, text(label).size(13).color(INK).width(Length::Fill), text(count).size(11).color(FAINT)]
        .spacing(10)
        .align_y(iced::Center);
    let c = container(r).padding([0, 10]).height(30).center_y(30).width(Length::Fill);
    if active { c.style(fill(FIELD, 6.0)).into() } else { c.into() }
}

fn torrent_row(t: &PTorrent) -> Element<'_, Message> {
    let bar_color = match t.kind {
        2 => DANGER,
        1 => FAINT,
        _ => ACCENT,
    };
    let body = column![
        row![
            text(&t.name).size(13).font(MEDIUM).color(INK).width(Length::Fill).wrapping(text::Wrapping::None),
            text(&t.size).size(12).color(DIM)
        ]
        .spacing(8),
        progress_bar(0.0..=1.0, t.progress).girth(3).style(move |_| progress_bar::Style {
            background: Background::Color(TRACK),
            bar: Background::Color(bar_color),
            border: Border { radius: 1.5.into(), ..Border::default() },
        }),
        row![
            text(format!("{}%", (t.progress * 100.0).round())).size(11).color(ACCENT),
            text(t.status).size(11).color(if t.kind == 2 { DANGER } else { DIM })
        ]
        .spacing(8),
    ]
    .spacing(4)
    .padding([8, 0]);
    column![
        container(row![place_icon(t.folder), body].spacing(14).align_y(iced::Center))
            .padding([0, 16])
            .height(57),
        hline()
    ]
    .into()
}

fn tab<'a>(label: &'a str, active: bool) -> Element<'a, Message> {
    let t = text(label).size(12).color(if active { INK } else { DIM }).font(if active { SEMIBOLD } else { FUNNEL });
    let c = container(t).center_x(Length::Fill).center_y(30);
    if active { c.style(fill(FIELD, 6.0)).into() } else { c.into() }
}

fn view(app: &App) -> Element<'_, Message> {
    let mut sidebar = column![text("Membrane").size(14).font(SEMIBOLD).color(INK).height(40)].spacing(2).padding(10);
    for (i, (l, c)) in placeholder_sides().into_iter().enumerate() {
        sidebar = sidebar.push(side_row(l, c, i == 0));
    }
    sidebar = sidebar
        .push(space().height(14))
        .push(side_row("Create torrent", "", false))
        .push(side_row("Statistics", "", false))
        .push(text("Folders").size(11).color(FAINT).height(30));
    for (l, c) in placeholder_folders() {
        sidebar = sidebar.push(side_row(l, c, false));
    }
    sidebar = sidebar.push(space().height(Length::Fill));
    for (k, v) in [("Download", "0 B/s"), ("Upload", "0 B/s"), ("Free space", "2.0 TB"), ("This month", "28.3 GB")] {
        sidebar = sidebar.push(row![text(k).size(11).color(FAINT).width(Length::Fill), text(v).size(11).color(INK)].height(22));
    }
    sidebar = sidebar.push(side_row("Settings", "", false));
    let sidebar = container(sidebar).width(200).height(Length::Fill).style(fill(SURFACE, 0.0));

    let toolbar = container(
        row![
            text("All torrents").size(14).font(SEMIBOLD).color(INK),
            space().width(Length::Fill),
            container(text("Search").size(12).color(FAINT)).padding([0, 10]).width(200).center_y(30).style(fill(FIELD, 6.0)),
            container(text("+ Add").size(12).font(SEMIBOLD).color(Color::WHITE)).center(30).width(64).style(fill(ACCENT, 6.0)),
        ]
        .spacing(12)
        .align_y(iced::Center),
    )
    .padding([0, 12])
    .height(49)
    .center_y(49);
    let list = scrollable(column(app.torrents.iter().map(torrent_row))).id(Id::new(LIST)).height(Length::Fill);
    let middle = column![toolbar, hline(), list].width(Length::Fill);

    let mut info = column![].spacing(2);
    for (k, v) in placeholder_details() {
        info = info.push(row![text(k).size(12).color(DIM).width(Length::Fill), text(v).size(12).color(INK)].height(20));
    }
    let graph = container(column![
        text("0 B/s").size(20).font(SEMIBOLD).color(ACCENT),
        space().height(Length::Fill),
        container(space()).width(Length::Fill).height(2).style(fill(GREEN, 0.0)),
    ])
    .padding([10, 12])
    .height(130)
    .style(|_: &Theme| container::Style {
        border: Border { color: LINE, width: 1.0, radius: 8.0.into() },
        ..container::Style::default()
    });
    let files = scrollable(column(app.files.iter().map(|(n, i)| {
        row![
            container(space()).width(14).height(14).style(fill(ACCENT, 3.0)),
            column![
                text(n).size(12).color(INK),
                row![
                    text(i).size(10).color(FAINT),
                    container(space()).width(120).height(3).style(fill(GREEN, 0.0)),
                    space().width(Length::Fill),
                    text("Normal").size(11).color(DIM)
                ]
                .spacing(8)
                .align_y(iced::Center)
            ]
            .spacing(4)
        ]
        .spacing(10)
        .padding([6, 0])
        .into()
    })))
    .height(Length::Fill);
    let panel = container(
        column![
            text(&app.torrents[0].name).size(15).font(SEMIBOLD).color(INK).wrapping(text::Wrapping::None),
            text("18.2 GB · added Oct 8").size(12).color(DIM),
            graph,
            info,
            row![tab("Overview", false), tab("Trackers", false), tab("Peers", false), tab("Files", true)].spacing(4),
            container(text("Search files").size(12).color(FAINT)).padding([0, 10]).center_y(30).width(Length::Fill).style(fill(FIELD, 6.0)),
            files,
        ]
        .spacing(10)
        .padding(16),
    )
    .width(380)
    .height(Length::Fill)
    .style(fill(SURFACE, 0.0));

    container(row![sidebar, vline(), middle, vline(), panel]).style(fill(BG, 0.0)).into()
}

fn main() -> iced::Result {
    iced::application(boot, update, view)
        .title("Membrane (iced prototype)")
        .subscription(subscription)
        .font(include_bytes!("../../fonts/FunnelSans-Regular.ttf").as_slice())
        .font(include_bytes!("../../fonts/FunnelSans-Medium.ttf").as_slice())
        .font(include_bytes!("../../fonts/FunnelSans-SemiBold.ttf").as_slice())
        .default_font(FUNNEL)
        .window_size((1280.0, 800.0))
        .run()
}
