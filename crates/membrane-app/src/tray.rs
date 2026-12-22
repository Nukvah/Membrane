//! The tray icon: speeds in the tooltip and menu, Show, Pause all, Resume all, Quit.
//!
//! Linux: a StatusNotifierItem over D-Bus (KDE, Cinnamon, Xfce, MATE, GNOME with the
//! AppIndicator extension that Debian ships). Windows: a notification-area icon.
//! Events arrive on any thread; the app hands them to the UI thread.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    PauseAll,
    ResumeAll,
    Quit,
}

pub type OnEvent = std::sync::Arc<dyn Fn(TrayEvent) + Send + Sync>;

/// What the icon shows besides the icon itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// "↓ 1.2 MB/s  ↑ 300 KB/s"
    pub speeds: String,
    /// "3 downloading · 2 seeding"
    pub counts: String,
}

pub struct Tray {
    imp: imp::Tray,
    shown: Status,
}

impl Tray {
    /// Put the icon in the tray. `None` when this desktop has no tray to show it in.
    pub fn start(on_event: OnEvent) -> Option<Self> {
        match imp::Tray::start(on_event) {
            Ok(imp) => Some(Self {
                imp,
                shown: Status::default(),
            }),
            Err(e) => {
                tracing::info!("no tray icon: {e}");
                None
            }
        }
    }

    pub fn set_status(&mut self, s: Status) {
        if s != self.shown {
            self.imp.set_status(&s);
            self.shown = s;
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{OnEvent, Status, TrayEvent};
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::{MenuItem, StandardItem};

    struct Item {
        on_event: OnEvent,
        status: Status,
        icon: Vec<ksni::Icon>,
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "membrane".into()
        }
        fn title(&self) -> String {
            "Membrane".into()
        }
        fn category(&self) -> ksni::Category {
            ksni::Category::ApplicationStatus
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Membrane".into(),
                description: [self.status.speeds.as_str(), self.status.counts.as_str()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n"),
                ..Default::default()
            }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            (self.on_event)(TrayEvent::Show);
        }
        fn menu(&self) -> Vec<MenuItem<Self>> {
            let item = |label: &str, ev: TrayEvent| -> MenuItem<Self> {
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |t: &mut Self| (t.on_event)(ev)),
                    ..Default::default()
                }
                .into()
            };
            let info = |label: &str| -> MenuItem<Self> {
                StandardItem {
                    label: label.replace('_', "__"),
                    enabled: false,
                    ..Default::default()
                }
                .into()
            };
            let mut menu = vec![info(&self.status.speeds)];
            if !self.status.counts.is_empty() {
                menu.push(info(&self.status.counts));
            }
            menu.extend([
                MenuItem::Separator,
                item("Show Membrane", TrayEvent::Show),
                item("Pause all", TrayEvent::PauseAll),
                item("Resume all", TrayEvent::ResumeAll),
                MenuItem::Separator,
                item("Quit", TrayEvent::Quit),
            ]);
            menu
        }
    }

    pub struct Tray(Handle<Item>);

    impl Tray {
        pub fn start(on_event: OnEvent) -> Result<Self, String> {
            let icon = [22u32, 32, 64]
                .iter()
                .map(|&size| {
                    // RGBA to ARGB.
                    // White: the panels Debian ships (GNOME's top bar, Xfce, KDE's default) are dark.
                    let (size, mut data) = crate::icon::rgba(crate::icon::Kind::TrayWhite, size);
                    for px in data.chunks_exact_mut(4) {
                        px.rotate_right(1);
                    }
                    ksni::Icon {
                        width: size as i32,
                        height: size as i32,
                        data,
                    }
                })
                .collect();
            let item = Item {
                on_event,
                status: Status::default(),
                icon,
            };
            item.spawn().map(Tray).map_err(|e| e.to_string())
        }

        pub fn set_status(&mut self, s: &Status) {
            let s = s.clone();
            self.0.update(move |t| t.status = s);
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            // Returns at once; the service ends in its own thread.
            let _ = self.0.shutdown();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{OnEvent, Status, TrayEvent};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Tray {
        icon: TrayIcon,
        speeds: MenuItem,
        counts: MenuItem,
        /// Whether the icon shown is the one for a light taskbar.
        light: bool,
    }

    /// The black M for a light taskbar, the white one for a dark taskbar, at the tray's own
    /// icon size (16 px at 100% scaling, 24 at 150%, 32 at 200%).
    fn tray_image(light: bool) -> Result<tray_icon::Icon, String> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        // SAFETY: plain call without pointers.
        let want = unsafe { GetSystemMetrics(SM_CXSMICON) };
        let want = if want > 0 { want as u32 } else { 16 };
        let kind = if light {
            crate::icon::Kind::TrayBlack
        } else {
            crate::icon::Kind::TrayWhite
        };
        let (size, px) = crate::icon::rgba(kind, want);
        tray_icon::Icon::from_rgba(px, size, size).map_err(|e| e.to_string())
    }

    /// The taskbar's own light or dark setting ("Choose your default Windows mode"), which
    /// can differ from the app theme. Dark when the value is missing, as on older Windows.
    fn taskbar_is_light() -> bool {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
        };
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("SystemUsesLightTheme");
        let mut value = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        // SAFETY: NUL-terminated names; value takes the len bytes a DWORD has.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut value as *mut u32).cast(),
                &mut len,
            )
        };
        status == 0 && value != 0
    }

    impl Tray {
        pub fn start(on_event: OnEvent) -> Result<Self, String> {
            let speeds = MenuItem::new("", false, None);
            let counts = MenuItem::new("", false, None);
            let show = MenuItem::new("Show Membrane", true, None);
            let pause = MenuItem::new("Pause all", true, None);
            let resume = MenuItem::new("Resume all", true, None);
            let quit = MenuItem::new("Quit", true, None);
            let menu = Menu::new();
            menu.append_items(&[
                &speeds,
                &counts,
                &PredefinedMenuItem::separator(),
                &show,
                &pause,
                &resume,
                &PredefinedMenuItem::separator(),
                &quit,
            ])
            .map_err(|e| e.to_string())?;
            let ids = [
                (show.id().clone(), TrayEvent::Show),
                (pause.id().clone(), TrayEvent::PauseAll),
                (resume.id().clone(), TrayEvent::ResumeAll),
                (quit.id().clone(), TrayEvent::Quit),
            ];
            let on_menu = on_event.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                if let Some((_, ev)) = ids.iter().find(|(id, _)| *id == e.id) {
                    on_menu(*ev);
                }
            })));
            // tray-icon takes this handler once per run; every icon after the first
            // reuses it, which is fine since `on_event` does the same each time.
            static CLICK_HANDLER: std::sync::Once = std::sync::Once::new();
            CLICK_HANDLER.call_once(move || {
                TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = e
                    {
                        on_event(TrayEvent::Show);
                    }
                }));
            });
            let light = taskbar_is_light();
            let icon = TrayIconBuilder::new()
                .with_icon(tray_image(light)?)
                .with_tooltip("Membrane")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| e.to_string())?;
            Ok(Self {
                icon,
                speeds,
                counts,
                light,
            })
        }

        pub fn set_status(&mut self, s: &Status) {
            self.speeds.set_text(&s.speeds);
            self.counts.set_text(&s.counts);
            let tip = format!("Membrane\n{}", s.speeds);
            let _ = self.icon.set_tooltip(Some(tip));
            // Called every second or so: follow a change of the taskbar's light or dark mode.
            let light = taskbar_is_light();
            if light != self.light
                && let Ok(image) = tray_image(light)
            {
                self.light = light;
                let _ = self.icon.set_icon(Some(image));
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            MenuEvent::set_event_handler(None);
        }
    }
}
