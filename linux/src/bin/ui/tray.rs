use std::sync::mpsc;
use std::time::Duration;

use gtk::glib;
use gtk4 as gtk;
use std::rc::Rc;

use super::{TrayAction, Ui};

pub fn install(ui: Rc<Ui>) {
    let (sender, receiver) = mpsc::channel::<TrayAction>();
    let tray = YtrayTray { sender };
    let service = ksni::TrayService::new(tray);
    let handle = service.handle();
    service.spawn();
    // GNOME hides SNI items unless the AppIndicator extension is installed;
    // the main window remains the fallback in that case.
    let _ = handle;

    let receiver = std::cell::RefCell::new(receiver);
    glib::timeout_add_local(Duration::from_millis(300), move || {
        while let Ok(action) = receiver.borrow_mut().try_recv() {
            super::handle_tray_action(&ui, action);
        }
        glib::ControlFlow::Continue
    });
}

struct YtrayTray {
    sender: mpsc::Sender<TrayAction>,
}

impl ksni::Tray for YtrayTray {
    fn id(&self) -> String {
        ytray_core::APP_ID.to_string()
    }

    fn title(&self) -> String {
        "YTray".into()
    }

    fn icon_name(&self) -> String {
        ytray_core::APP_ID.to_string()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "YTray".into(),
            description: "多身份浏览器实例工作台".into(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "打开管理台".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(TrayAction::Show);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "新建实例".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(TrayAction::NewInstance);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "停止全部实例".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(TrayAction::StopAll);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "退出 YTray".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(TrayAction::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}
