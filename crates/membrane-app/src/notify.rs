//! Desktop notifications (download finished, data cap). Sent from a short-lived thread,
//! so a slow notification service never holds up the window.

pub fn send(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), body.to_owned());
    std::thread::Builder::new()
        .name("notify".into())
        .spawn(move || {
            let mut n = notify_rust::Notification::new();
            n.summary(&title).body(&body).appname("Membrane");
            match n.show() {
                Ok(_) => tracing::info!("notification sent: {title}"),
                Err(e) => tracing::warn!("notification not shown: {e}"),
            }
        })
        .ok();
}
