//! The Feeds page and Settings › Feeds: what the window is shown of [`crate::feeds`], and
//! its actions (`FeedsData.*`). Feeds are this computer's own, also while the window shows
//! another Membrane.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use membrane_core::{AddRequest, Source};
use serde_json::{Value, json};

use crate::{
    App, AppWindow,
    feeds::{
        Probe, ToAdd,
        fetch::Done,
        rule::{Rule, Verdict},
        store::{FeedSettings, State},
        unix_now,
    },
    format, notify, open, with_app, with_app_later,
};

/// The Feeds view in the window's `view` property.
pub const FEEDS_VIEW: i32 = 4;

/// Monogram colours, by feed id.
const HUES: [u32; 8] = [222, 152, 28, 280, 340, 190, 45, 100];

/// Answers from the fetch thread come back to the main thread here.
fn on_fetched(d: Done) {
    with_app_later(move |app, ui| app.feeds_done(ui, d));
}

fn capped(app: &App) -> bool {
    app.usage.month.capped && !app.usage.month.carry_on
}

fn clock(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|d| d.format("%H:%M").to_string())
        .unwrap_or_default()
}

/// "Today", "Yesterday" or "Dec 19", and the time or date to show beside the item.
fn when(t: i64) -> (String, String) {
    let Some(d) = Local.timestamp_opt(t, 0).single() else {
        return (String::new(), String::new());
    };
    let today = Local::now().date_naive();
    let day = d.date_naive();
    let label = if day == today {
        "Today".to_owned()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".to_owned()
    } else {
        format::day(day)
    };
    (label, d.format("%H:%M").to_string())
}

fn every_text(min: u64) -> String {
    if min.is_multiple_of(60) {
        format!("every {} h", min / 60)
    } else {
        format!("every {min} min")
    }
}

/// UTF-16 offsets of byte ranges, for highlighting in the window.
fn utf16(title: &str, hits: &[(usize, usize)]) -> Vec<[usize; 2]> {
    let at = |b: usize| {
        title
            .get(..b)
            .map(|s| s.encode_utf16().count())
            .unwrap_or(0)
    };
    hits.iter().map(|(a, b)| [at(*a), at(*b)]).collect()
}

fn args(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

fn arg_u32(a: &[Value], i: usize) -> u32 {
    a.get(i).and_then(Value::as_i64).unwrap_or(0).max(0) as u32
}

fn arg_key(a: &[Value], i: usize) -> u64 {
    a.get(i)
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn arg_str(a: &[Value], i: usize) -> String {
    a.get(i).and_then(Value::as_str).unwrap_or("").to_owned()
}

/// Sets up `FeedsData.<name>`: the window's arguments as a list.
fn on(ui: &AppWindow, name: &'static str, f: fn(&mut App, &AppWindow, Vec<Value>)) {
    ui.props().callbacks.register(name, move |v| {
        let a = args(&v);
        with_app(move |app, ui| f(app, ui, a));
        Ok(Value::Null)
    });
}

pub fn wire(ui: &AppWindow) {
    on(ui, "FeedsData.look", |app, ui, a| {
        app.feeds.look(&arg_str(&a, 0), &on_fetched);
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.look-cancel", |app, ui, _| {
        app.feeds.probe = None;
        app.push_feeds(ui);
    });
    // add(url, name, minutes or 0, everything)
    on(ui, "FeedsData.add", |app, ui, a| {
        let every = Some(arg_u32(&a, 2)).filter(|m| *m > 0);
        let everything = a.get(3).and_then(Value::as_bool).unwrap_or(false);
        let id = app
            .feeds
            .add_feed(&arg_str(&a, 0), &arg_str(&a, 1), every, everything);
        app.feeds.check_now(Some(id), &on_fetched);
        ui.props().feeds_data.feed.set(id as i32);
        app.push_feeds(ui);
    });
    // edit(id, url, name, minutes or 0)
    on(ui, "FeedsData.edit", |app, ui, a| {
        let every = Some(arg_u32(&a, 3)).filter(|m| *m > 0);
        app.feeds
            .edit_feed(arg_u32(&a, 0), &arg_str(&a, 1), &arg_str(&a, 2), every);
        app.feeds.probe = None;
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.remove", |app, ui, a| {
        app.feeds.remove_feed(arg_u32(&a, 0));
        ui.props().feeds_data.feed.set(-1);
        app.push_feeds(ui);
    });
    // check(id), or every feed for -1.
    on(ui, "FeedsData.check", |app, ui, a| {
        let id = a
            .first()
            .and_then(Value::as_i64)
            .filter(|i| *i > 0)
            .map(|i| i as u32);
        app.feeds.check_now(id, &on_fetched);
        app.push_feeds(ui);
    });
    // download(feed, key, paused): by hand, to the default folder.
    on(ui, "FeedsData.download", |app, ui, a| {
        let paused = a
            .get(2)
            .and_then(Value::as_bool)
            .unwrap_or(!app.settings.settings.downloads.start_now);
        if let Some(add) = app
            .feeds
            .take_by_hand(arg_u32(&a, 0), arg_key(&a, 1), paused)
        {
            app.feeds_add(vec![add]);
        }
        app.push_feeds(ui);
    });
    // Download to…: the Add torrent window, to pick the folder and files.
    on(ui, "FeedsData.download-to", |app, ui, a| {
        if let Some(it) = app.feeds.item(arg_u32(&a, 0), arg_key(&a, 1)) {
            app.feeds.mark_seen(arg_u32(&a, 0), it.key);
            app.open_sources(ui, vec![it.link], false);
        }
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.open-page", |app, _, a| {
        if let Some(it) = app.feeds.item(arg_u32(&a, 0), arg_key(&a, 1)) {
            let url = if it.page.is_empty() { it.link } else { it.page };
            if url.starts_with("http://") || url.starts_with("https://") {
                open::url(&url);
            }
        }
    });
    on(ui, "FeedsData.seen", |app, ui, a| {
        app.feeds.mark_seen(arg_u32(&a, 0), arg_key(&a, 1));
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.show-in-list", |app, ui, a| {
        let hash = app
            .feeds
            .item(arg_u32(&a, 0), arg_key(&a, 1))
            .and_then(|i| i.hash);
        ui.set_filter(0);
        ui.invoke_filter_changed(0);
        if let Some(h) = hash
            && let Some(r) = app
                .local()
                .all()
                .iter()
                .find(|r| r.info_hash.eq_ignore_ascii_case(&h))
        {
            let id = r.id;
            app.list.press(id, false, false);
        }
        ui.set_view(0);
        ui.invoke_view_changed(0);
        app.push_list(ui);
    });
    // make-rule(feed, key): a rule from the item's title, for its feed.
    on(ui, "FeedsData.make-rule", |app, ui, a| {
        let feed = arg_u32(&a, 0);
        let Some(it) = app.feeds.item(feed, arg_key(&a, 1)) else {
            return;
        };
        let id = app.feeds.new_rule(Some(&it.title));
        if let Some(r) = app.feeds.cfg.rules.iter().find(|r| r.id == id).cloned() {
            app.feeds.set_rule(Rule {
                feeds: vec![feed],
                ..r
            });
        }
        ui.props().feeds_data.rule.set(id as i32);
        ui.props().feeds_data.tab.set(1);
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.rule-new", |app, ui, _| {
        let id = app.feeds.new_rule(None);
        ui.props().feeds_data.rule.set(id as i32);
        app.push_feeds(ui);
    });
    // rule-set(fields): the editor's fields; counts and episodes stay.
    on(ui, "FeedsData.rule-set", |app, ui, a| {
        let Some(edit) = a.first() else { return };
        let id = edit.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
        let Some(old) = app.feeds.cfg.rules.iter().find(|r| r.id == id).cloned() else {
            return;
        };
        let mut v = serde_json::to_value(&old).unwrap_or_default();
        for k in [
            "name",
            "on",
            "feeds",
            "must",
            "must_not",
            "regex",
            "min_gb",
            "max_gb",
            "episodes_once",
            "from_episode",
            "paused",
            "notify",
        ] {
            if let (Some(n), Some(obj)) = (edit.get(k), v.as_object_mut()) {
                obj.insert(k.to_owned(), n.clone());
            }
        }
        if let Ok(r) = serde_json::from_value::<Rule>(v) {
            app.feeds.set_rule(r);
        }
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.rule-toggle", |app, ui, a| {
        let on = a.get(1).and_then(Value::as_bool).unwrap_or(true);
        if let Some(r) = app
            .feeds
            .cfg
            .rules
            .iter()
            .find(|r| r.id == arg_u32(&a, 0))
            .cloned()
        {
            app.feeds.set_rule(Rule { on, ..r });
        }
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.rule-remove", |app, ui, a| {
        app.feeds.remove_rule(arg_u32(&a, 0));
        let next = app
            .feeds
            .cfg
            .rules
            .first()
            .map(|r| r.id as i32)
            .unwrap_or(0);
        ui.props().feeds_data.rule.set(next);
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.rule-duplicate", |app, ui, a| {
        if let Some(id) = app.feeds.duplicate_rule(arg_u32(&a, 0)) {
            ui.props().feeds_data.rule.set(id as i32);
        }
        app.push_feeds(ui);
    });
    // rule-folder(id, path): a favourite, or "" for the default folder.
    on(ui, "FeedsData.rule-folder", |app, ui, a| {
        let path = arg_str(&a, 1);
        app.set_rule_folder(arg_u32(&a, 0), (!path.is_empty()).then_some(path));
        app.push_feeds(ui);
    });
    // Change…: any folder, picked in the system's dialog.
    on(ui, "FeedsData.rule-browse", |app, _, a| {
        if app.native_dialog_open {
            return;
        }
        app.native_dialog_open = true;
        let id = arg_u32(&a, 0);
        let start = app.default_save_dir();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Save this rule's downloads to")
                .set_directory(start)
                .pick_folder();
            with_app_later(move |app, ui| {
                app.native_dialog_open = false;
                if let Some(p) = picked {
                    app.set_rule_folder(id, Some(p.display().to_string()));
                    app.push_feeds(ui);
                }
            });
        });
    });
    // Download the matches already in the feed, which a new rule leaves alone.
    on(ui, "FeedsData.rule-take-old", |app, ui, a| {
        let id = arg_u32(&a, 0);
        let Some(rule) = app.feeds.cfg.rules.iter().find(|r| r.id == id).cloned() else {
            return;
        };
        let adds: Vec<ToAdd> = app
            .feeds
            .preview(&rule)
            .into_iter()
            .filter(|(it, v, _)| {
                *v == Verdict::Take && matches!(it.state, State::New | State::Seen)
            })
            .filter_map(|(it, _, _)| {
                let feed = app.feeds.cfg.feeds.iter().find(|f| {
                    app.feeds.items.as_ref().is_some_and(|m| {
                        m.get(&f.id)
                            .is_some_and(|l| l.iter().any(|i| i.key == it.key))
                    })
                })?;
                Some(ToAdd {
                    feed: feed.id,
                    key: it.key,
                    title: it.title,
                    link: it.link,
                    save_dir: rule.save_dir.clone(),
                    paused: rule.paused,
                    rule: Some(rule.id),
                    notify: false,
                })
            })
            .collect();
        app.feeds_add(adds);
        app.push_feeds(ui);
    });
    on(ui, "FeedsData.settings-set", |app, ui, a| {
        if let Some(s) = a
            .first()
            .and_then(|v| serde_json::from_value::<FeedSettings>(v.clone()).ok())
        {
            app.feeds.set_settings(s);
        }
        app.push_feeds(ui);
    });
    // The page shows or hides another tab, feed or filter: the window set the property.
    on(ui, "FeedsData.changed", |app, ui, _| app.push_feeds(ui));
}

impl App {
    /// The window switched views: the Feeds page loads its items, or lets them go.
    pub(crate) fn feeds_view_changed(&mut self, ui: &AppWindow, view: i32) {
        if view == FEEDS_VIEW {
            self.feeds.open_page();
        } else if self.feeds.items.is_some() {
            self.feeds.close_page();
        }
        self.push_feeds(ui);
    }

    /// Every second: feeds that are due are read; waiting rule downloads go once the cap lifts.
    pub(crate) fn feeds_tick(&mut self) {
        let capped = capped(self);
        self.feeds.tick(capped, &on_fetched);
        if !capped && !self.feeds.cfg.waiting.is_empty() {
            let adds = self.feeds.release_waiting();
            self.feeds_add(adds);
        }
    }

    fn feeds_done(&mut self, ui: &AppWindow, d: Done) {
        let capped = capped(self);
        let adds = self.feeds.on_done(d, capped);
        self.feeds_add(adds);
        for n in std::mem::take(&mut self.feeds.notices) {
            self.notice(ui, n);
        }
        self.push_feeds(ui);
    }

    fn set_rule_folder(&mut self, id: u32, path: Option<String>) {
        if let Some(r) = self.feeds.cfg.rules.iter().find(|r| r.id == id).cloned() {
            self.feeds.set_rule(Rule {
                save_dir: path,
                ..r
            });
        }
    }

    /// Hands feed items to the engine, the same way Add torrent does.
    fn feeds_add(&mut self, adds: Vec<ToAdd>) {
        for a in adds {
            let Some(src) = Source::parse(&a.link) else {
                self.feeds.added(&a, false);
                continue;
            };
            let mut req = AddRequest::new(src);
            req.paused = a.paused;
            req.save_dir = a.save_dir.as_ref().map(PathBuf::from);
            let req = self.prepare(req);
            self.engine().add_then(req, move |ok| {
                with_app_later(move |app, ui| {
                    app.feeds.added(&a, ok);
                    if ok && a.notify {
                        notify::send("Added from a feed", &a.title);
                    }
                    app.push_feeds(ui);
                })
            });
        }
    }

    /// Sends the window what it shows of feeds. Item lists only while the page is open.
    pub(crate) fn push_feeds(&mut self, ui: &AppWindow) {
        let d = &ui.props().feeds_data;
        let f = &self.feeds;
        let counts = f.fresh_counts();
        d.fresh.set(counts.values().sum::<usize>() as i32);
        let now = unix_now();
        let now_i = std::time::Instant::now();

        let feeds: Vec<Value> = f
            .cfg
            .feeds
            .iter()
            .map(|feed| {
                let every = f.every(feed).as_secs() / 60;
                let asks = feed.ttl_min.is_some_and(|t| t as u64 >= every && feed.every_min.is_none_or(|m| (m as u64) < every));
                let error = feed.error.as_ref().map(|e| {
                    match f.next_due(feed.id).map(|t| t.saturating_duration_since(now_i).as_secs() as i64) {
                        Some(s) => format!("{e} · trying again at {}", clock(now + s)),
                        None => e.clone(),
                    }
                });
                json!({
                    "id": feed.id,
                    "name": feed.name,
                    "url": masked(&feed.url),
                    "rawUrl": feed.url,
                    "hue": HUES[(feed.id as usize).wrapping_sub(1) % HUES.len()],
                    "fresh": counts.get(&feed.id).copied().unwrap_or(0),
                    "items": f.items.as_ref().and_then(|m| m.get(&feed.id)).map(Vec::len).unwrap_or(0),
                    "every": if asks { format!("{} · the feed asks for it", every_text(every)) } else { every_text(every) },
                    "everyMin": feed.every_min.unwrap_or(0),
                    "ttl": feed.ttl_min.unwrap_or(0),
                    "checked": feed.checked.map(|c| format!("checked {}", clock(c))).unwrap_or_else(|| "not read yet".into()),
                    "error": error.unwrap_or_default(),
                    "busy": f.is_busy(feed.id),
                })
            })
            .collect();
        d.feeds.set(Value::Array(feeds));

        let rule_name = |id: Option<u32>| {
            id.and_then(|i| f.cfg.rules.iter().find(|r| r.id == i))
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "a rule".into())
        };
        let items: Vec<Value> = match &f.items {
            Some(m) => {
                let mut all: Vec<(u32, &crate::feeds::store::Item)> = f
                    .cfg
                    .feeds
                    .iter()
                    .flat_map(|fd| m.get(&fd.id).into_iter().flatten().map(move |i| (fd.id, i)))
                    .collect();
                all.sort_by(|a, b| b.1.date.cmp(&a.1.date).then(b.1.seen.cmp(&a.1.seen)));
                all.into_iter()
                    .map(|(feed, it)| {
                        let (day, time) = when(it.date);
                        let (state, tag) = match it.state {
                            State::New => (0, it.note.clone()),
                            State::Ruled => (1, format!("Added by {}", rule_name(it.rule))),
                            State::Added => (2, "Added".to_owned()),
                            State::Skipped => (
                                3,
                                format!("Skipped by {} · {}", rule_name(it.rule), it.note),
                            ),
                            State::Seen => (4, it.note.clone()),
                            State::Failed if it.note.is_empty() => {
                                (5, "Couldn't add it".to_owned())
                            }
                            State::Failed => (5, format!("Couldn't add · {}", it.note)),
                            State::Waiting => (6, it.note.clone()),
                        };
                        json!({
                            "feed": feed,
                            "key": it.key.to_string(),
                            "title": it.title,
                            "link": it.link,
                            "size": it.size.map(format::size).unwrap_or_default(),
                            "day": day,
                            "time": time,
                            "state": state,
                            "tag": tag,
                            "page": !it.page.is_empty() || it.link.starts_with("http"),
                            "hash": it.hash.is_some(),
                        })
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        d.items.set(Value::Array(items));

        let feed_label = |r: &Rule| -> String {
            if r.feeds.is_empty() {
                return "All feeds".into();
            }
            let names: Vec<&str> = r
                .feeds
                .iter()
                .filter_map(|id| f.cfg.feeds.iter().find(|x| x.id == *id))
                .map(|x| x.name.as_str())
                .collect();
            names.join(", ")
        };
        let rules: Vec<Value> = f
            .cfg
            .rules
            .iter()
            .map(|r| {
                let done = if r.on { format!("{} added", r.added) } else { "off".to_owned() };
                json!({ "id": r.id, "name": r.name, "on": r.on, "sub": format!("{done} · {}", feed_label(r)) })
            })
            .collect();
        d.rules.set(Value::Array(rules));

        let mut pick = d.rule.get();
        if !f.cfg.rules.iter().any(|r| r.id as i32 == pick) {
            pick = f.cfg.rules.first().map(|r| r.id as i32).unwrap_or(0);
            d.rule.set(pick);
        }
        let editing = f.cfg.rules.iter().find(|r| r.id as i32 == pick);
        match editing {
            Some(r) => {
                let since = Local
                    .timestamp_opt(r.created, 0)
                    .single()
                    .map(|d| format::day(d.date_naive()))
                    .unwrap_or_default();
                let last = r
                    .last_added
                    .map(|t| {
                        let (day, time) = when(t);
                        if day == "Today" {
                            format!(" · last at {time}")
                        } else {
                            format!(" · last {}", day.to_lowercase())
                        }
                    })
                    .unwrap_or_default();
                let folder = r
                    .save_dir
                    .clone()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.default_save_dir());
                let favs: Vec<Value> = self
                    .favorites
                    .list
                    .iter()
                    .map(|p| json!({ "label": folder_name(p), "path": p.display().to_string() }))
                    .collect();
                let mut v = serde_json::to_value(r).unwrap_or_default();
                if let Some(o) = v.as_object_mut() {
                    let since = if r.added == 0 {
                        format!("Made {since} · nothing added yet")
                    } else {
                        format!("{} added since {since}{last}", r.added)
                    };
                    o.insert("since".into(), json!(since));
                    o.insert("folderLabel".into(), json!(folder_name(&folder)));
                    o.insert("folderPath".into(), json!(folder.display().to_string()));
                    o.insert("folderFav".into(), json!(self.favorites.contains(&folder)));
                    o.insert("folderDefault".into(), json!(r.save_dir.is_none()));
                    o.insert("favorites".into(), Value::Array(favs));
                    o.insert(
                        "problem".into(),
                        json!(
                            crate::feeds::rule::Matcher::new(r)
                                .problem
                                .unwrap_or_default()
                        ),
                    );
                    o.insert("taken".into(), json!(r.taken.len()));
                }
                d.editor.set(v);
                let rows = f.preview(r);
                let scope: usize = f
                    .cfg
                    .feeds
                    .iter()
                    .filter(|x| r.feeds.is_empty() || r.feeds.contains(&x.id))
                    .filter_map(|x| f.items.as_ref().and_then(|m| m.get(&x.id)))
                    .map(Vec::len)
                    .sum();
                let takes = rows.iter().filter(|(_, v, _)| *v == Verdict::Take).count();
                let old = rows
                    .iter()
                    .filter(|(it, v, _)| {
                        *v == Verdict::Take && matches!(it.state, State::New | State::Seen)
                    })
                    .count();
                let list: Vec<Value> = rows
                    .iter()
                    .take(40)
                    .map(|(it, v, hits)| {
                        let why = match (v, it.state) {
                            (Verdict::Take, State::Ruled | State::Added) => {
                                let (day, time) = when(it.seen);
                                if day == "Today" { format!("added at {time}") } else { format!("added {}", day.to_lowercase()) }
                            }
                            (Verdict::Take, State::Waiting) => "waits for next month".into(),
                            (Verdict::Take, _) => "would download".into(),
                            (Verdict::Skip(w), _) => w.clone(),
                            (Verdict::Miss, _) => String::new(),
                        };
                        json!({ "title": it.title, "take": *v == Verdict::Take, "why": why, "hits": utf16(&it.title, hits) })
                    })
                    .collect();
                d.preview.set(json!({
                    "summary": if scope == 0 { "No items read yet".to_owned() } else { format!("{takes} of {scope} items match · follows what you type") },
                    "rows": list,
                    "old": old,
                }));
            }
            None => {
                d.editor.set(Value::Null);
                d.preview.set(Value::Null);
            }
        }

        let ok = f.cfg.feeds.iter().filter(|x| x.error.is_none()).count();
        let last = f.cfg.feeds.iter().filter_map(|x| x.checked).max();
        let next = f
            .next_check()
            .map(|t| now + t.saturating_duration_since(now_i).as_secs() as i64);
        let stopped = if !f.cfg.settings.on {
            Some("Feeds are off in Settings › Feeds")
        } else if capped(self) && !f.cfg.settings.check_when_capped {
            Some("Waiting for next month (data cap)")
        } else {
            None
        };
        d.status.set(json!({
            "next": stopped.map(str::to_owned).or_else(|| next.map(|n| format!("Next check {}", clock(n)))).unwrap_or_default(),
            "checked": last.map(|l| format!("Checked {} · {ok} of {} feeds OK", clock(l), f.cfg.feeds.len())).unwrap_or_default(),
            "allOk": ok == f.cfg.feeds.len(),
        }));

        let mut s = serde_json::to_value(&f.cfg.settings).unwrap_or_default();
        if let Some(o) = s.as_object_mut() {
            o.insert("feeds".into(), json!(f.cfg.feeds.len()));
            o.insert("rules".into(), json!(f.cfg.rules.len()));
        }
        d.settings.set(s);

        d.probe.set(match &f.probe {
            None => Value::Null,
            Some(Probe::Reading(url)) => json!({ "state": "reading", "url": url }),
            Some(Probe::Failed { url, why }) => json!({ "state": "failed", "url": url, "why": why }),
            Some(Probe::Found { url, title, items, newest, magnets, sizes, ttl }) => {
                let mut bits = vec![format!("{items} items")];
                if let Some(n) = newest {
                    bits.push(format!("newest {}", ago(now - n)));
                }
                bits.push(match (magnets, sizes) {
                    (true, true) => "magnet links with sizes".into(),
                    (true, false) => "magnet links".into(),
                    (false, true) => ".torrent links with sizes".into(),
                    (false, false) => ".torrent links".into(),
                });
                json!({ "state": "found", "url": url, "title": title, "line": bits.join(" · "), "ttl": ttl.unwrap_or(0) })
            }
        });
    }
}

fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn ago(secs: i64) -> String {
    match secs.max(0) {
        s if s < 3600 => format!("{} min ago", (s / 60).max(1)),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

/// Passkeys and tokens in a feed's address are not shown.
fn masked(url: &str) -> String {
    let Ok(mut u) = reqwest::Url::parse(url) else {
        return url.to_owned();
    };
    let secret = |k: &str| {
        let k = k.to_ascii_lowercase();
        [
            "passkey", "key", "token", "auth", "apikey", "api_key", "secret", "pass", "uid",
            "rsskey",
        ]
        .iter()
        .any(|s| k == *s)
    };
    if !u.query_pairs().any(|(k, _)| secret(&k)) {
        return url.to_owned();
    }
    let pairs: Vec<(String, String)> = u
        .query_pairs()
        .map(|(k, v)| {
            let v = if secret(&k) {
                "•••••".to_owned()
            } else {
                v.into_owned()
            };
            (k.into_owned(), v)
        })
        .collect();
    u.query_pairs_mut().clear().extend_pairs(pairs);
    u.to_string().replace("%E2%80%A2", "•")
}
