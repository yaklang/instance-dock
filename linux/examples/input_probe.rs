//! Minimal GTK window used to verify desktop input injection end to end.
//!
//! Usage: cargo run --example input_probe -- /tmp/ytray-input-probe.log
//!
//! The window writes every click, typed character and key press to the log and
//! paints a red square at the last click position, so a screenshot taken after
//! injection proves both delivery and coordinates.

use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

fn append(path: &PathBuf, line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn main() {
    let log_path = std::env::var_os("PROBE_LOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/ytray-input-probe.log"));
    let _ = std::fs::remove_file(&log_path);
    let log = Rc::new(log_path);

    let application = gtk::Application::builder()
        .application_id("io.yaklang.ytray.inputprobe")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let log_for_activate = log.clone();
    application.connect_activate(move |application| {
        let window = gtk::ApplicationWindow::builder()
            .application(application)
            .title("YTray Input Probe")
            .default_width(900)
            .default_height(600)
            .build();

        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("type here"));
        entry.set_margin_top(8);
        entry.set_margin_start(8);
        entry.set_margin_end(8);
        entry.set_hexpand(true);

        let area = gtk::DrawingArea::new();
        area.set_vexpand(true);

        let clicks: Rc<RefCell<Option<(f64, f64)>>> = Rc::new(RefCell::new(None));
        let clicks_for_draw = clicks.clone();
        area.set_draw_func(move |_, context, width, height| {
            context.set_source_rgb(1.0, 1.0, 1.0);
            context.rectangle(0.0, 0.0, width as f64, height as f64);
            let _ = context.fill();
            if let Some((x, y)) = *clicks_for_draw.borrow() {
                context.set_source_rgb(0.85, 0.1, 0.1);
                context.rectangle(x - 20.0, y - 20.0, 40.0, 40.0);
                let _ = context.fill();
            }
        });

        {
            let log = log_for_activate.clone();
            let clicks = clicks.clone();
            let area_for_click = area.clone();
            let gesture = gtk::GestureClick::new();
            gesture.connect_pressed(move |_gesture, _count, x, y| {
                append(&log, &format!("click x={x:.1} y={y:.1}"));
                *clicks.borrow_mut() = Some((x, y));
                area_for_click.queue_draw();
            });
            area.add_controller(gesture);
        }
        {
            let log = log_for_activate.clone();
            entry.connect_changed(move |entry| {
                append(&log, &format!("text={}", entry.text()));
            });
        }
        {
            let log = log_for_activate.clone();
            let controller = gtk::EventControllerKey::new();
            controller.connect_key_pressed(move |_, key, _code, _state| {
                append(
                    &log,
                    &format!("key keyval={}", key.name().unwrap_or_default()),
                );
                gtk::glib::Propagation::Proceed
            });
            window.add_controller(controller);
        }

        let layout = gtk::Box::new(gtk::Orientation::Vertical, 8);
        layout.append(&entry);
        layout.append(&area);
        window.set_child(Some(&layout));
        window.present();
        if std::env::var_os("PROBE_FULLSCREEN").is_some() {
            window.fullscreen();
        }
        entry.grab_focus();
        append(&log, &format!("ready pid={}", std::process::id()));
    });
    application.run();
}
