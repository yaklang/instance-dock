//! StatusNotifierItem tray. GNOME hides SNI items unless the AppIndicator
//! extension is installed; the in-window status bar remains the fallback.

use std::sync::mpsc::Sender;

use super::{TrayAction, UiEvent};

pub fn install(sender: Sender<UiEvent>) {
    let tray = YtrayTray { sender };
    let service = ksni::TrayService::new(tray);
    service.spawn();
}

struct YtrayTray {
    sender: Sender<UiEvent>,
}

impl ksni::Tray for YtrayTray {
    fn id(&self) -> String {
        crate::APP_ID.to_string()
    }

    fn title(&self) -> String {
        "YTray".into()
    }

    fn icon_name(&self) -> String {
        crate::APP_ID.to_string()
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
        let send = |action: TrayAction| {
            let sender = self.sender.clone();
            Box::new(move |_: &mut Self| {
                let _ = sender.send(UiEvent::Tray(action));
            }) as Box<dyn Fn(&mut Self)>
        };
        vec![
            StandardItem {
                label: "无代理启动".into(),
                activate: send(TrayAction::NewQuick),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "使用 HTTP 代理启动".into(),
                activate: send(TrayAction::NewProxy),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "全部管理".into(),
                activate: send(TrayAction::Show),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "停止全部实例".into(),
                activate: send(TrayAction::StopAll),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "检查 YTray 更新…".into(),
                activate: send(TrayAction::CheckUpdate),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "退出 YTray".into(),
                activate: send(TrayAction::Quit),
                ..Default::default()
            }
            .into(),
        ]
    }
}
