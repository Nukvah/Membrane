include!("../../data.rs");

use slint::{ModelRc, VecModel};

slint::include_modules!();

fn main() {
    let ui = MainWindow::new().unwrap();
    let torrents: Vec<Torrent> = placeholder_torrents()
        .into_iter()
        .map(|t| Torrent {
            name: t.name.into(),
            size: t.size.into(),
            progress: t.progress,
            status: t.status.into(),
            kind: t.kind,
            folder: t.folder,
        })
        .collect();
    let side = |v: Vec<(&str, &str)>| -> ModelRc<Side> {
        ModelRc::new(VecModel::from(v.into_iter().map(|(l, c)| Side { label: l.into(), count: c.into() }).collect::<Vec<_>>()))
    };
    ui.set_torrents(ModelRc::new(VecModel::from(torrents)));
    ui.set_sides(side(placeholder_sides()));
    ui.set_folders(side(placeholder_folders()));
    ui.set_details(ModelRc::new(VecModel::from(
        placeholder_details().into_iter().map(|(k, v)| Pair { key: k.into(), value: v.into() }).collect::<Vec<_>>(),
    )));
    ui.set_files(ModelRc::new(VecModel::from(
        placeholder_files().into_iter().map(|(n, i)| FileItem { name: n.into(), info: i.into(), progress: 1.0 }).collect::<Vec<_>>(),
    )));

    let _timer = slint::Timer::default();
    if scroll_mode() {
        let weak = ui.as_weak();
        let mut dir = -1.0f32;
        _timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(16), move || {
            let Some(ui) = weak.upgrade() else { return };
            // viewport-y goes from 0 down to -(content - visible).
            let max = ui.get_list_max();
            let y = ui.get_list_y() + dir * 12.0;
            let y = y.clamp(-max, 0.0);
            if y <= -max || y >= 0.0 {
                dir = -dir;
            }
            ui.set_list_y(y);
        });
    }
    ui.run().unwrap();
}
