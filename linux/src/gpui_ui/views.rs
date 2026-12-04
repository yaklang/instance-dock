use std::sync::Arc;

use chrono::Utc;
use gpui::{
    div, img, prelude::*, px, rgb, rgba, svg, Context, Div, Image, ImageFormat, ImageSource,
    MouseButton, ObjectFit, Render, SharedString, Stateful, Window,
};

use super::theme::{Theme, ThemeMode};
use super::{Action, Console, Page, UpdatePhase};
use crate::models::{BrowserInstance, BrowserPlugin, BrowserRuntime, InstanceStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    QuickUrl,
    DialogUrl,
    DialogPort,
    DialogFlags,
    SettingsHomeUrl,
    SettingsPort,
    SettingsFlags,
    RuntimePath,
    PluginPath,
    ProxyServer,
    ProxyRemark,
    ProxyUser,
    ProxyPass,
    McpPort,
    TemplateName,
    TemplateRegion,
    TemplateLanguage,
    TemplateTimezone,
    TemplateViewportWidth,
    TemplateViewportHeight,
    Search,
}

impl Console {
    pub(crate) fn render_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::new(self.theme_mode, window.appearance());
        self.theme = theme;
        let feedback = self
            .snapshot
            .desktop_feedback
            .as_ref()
            .filter(|feedback| feedback.visible())
            .cloned();
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.bg)
            .text_color(theme.text)
            .font_family(theme.font())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.render_titlebar(&theme, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(self.render_sidebar(&theme, cx))
                    .child(self.render_main(&theme, cx)),
            )
            .child(self.render_status_bar(&theme, cx));
        if let Some(feedback) = feedback.as_ref() {
            root = root
                .border_2()
                .border_color(rgba((feedback.phase_color() << 8) | 0xff));
        }
        if self.theme_menu {
            root = root.child(self.render_theme_menu(&theme, cx));
        }
        if self.update_menu {
            root = root.child(self.render_update_popup(&theme, cx));
        }
        if self.dialog.is_some() {
            root = root.child(self.render_wizard(&theme, cx));
        }
        if let Some(feedback) = feedback.as_ref() {
            root = root.child(self.render_desktop_feedback(feedback, &theme));
        }
        if let Some((message, at)) = self.toast.clone() {
            if at.elapsed().as_secs() < 5 {
                root = root.child(self.render_toast(message, &theme));
            }
        }
        root
    }

    fn render_titlebar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(48.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(theme.titlebar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(8.))
                            .bg(theme.accent)
                            .text_color(rgb(0xffffff))
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("Y"),
                    )
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("YTray"),
                    )
                    .child(div().text_size(px(11.5)).text_color(theme.muted).child("·"))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.secondary)
                            .child("多身份工作台"),
                    )
                    .child(
                        div()
                            .id("version-button")
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(7.))
                            .py(px(2.))
                            .rounded_full()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if self.update.available_version().is_some() {
                                theme.accent
                            } else {
                                theme.border
                            })
                            .bg(if self.update.available_version().is_some() {
                                theme.accent_soft
                            } else {
                                theme.muted_bg
                            })
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if self.update.available_version().is_some() {
                                theme.accent
                            } else {
                                theme.muted
                            })
                            .hover(move |style| style.bg(theme.card_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.on_action(Action::ToggleUpdateMenu, window, cx)
                                }),
                            )
                            .child(format!(
                                "v{}",
                                self.update.available_version().unwrap_or(crate::VERSION)
                            ))
                            .when(self.update.available_version().is_some(), |pill| {
                                pill.child(
                                    div().w(px(5.)).h(px(5.)).rounded_full().bg(theme.accent),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("theme-button")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(38.))
                            .h(px(32.))
                            .mr_1()
                            .rounded_md()
                            .cursor_pointer()
                            .font_family("DejaVu Sans")
                            .text_size(px(17.))
                            .text_color(if self.theme_menu {
                                theme.accent
                            } else {
                                theme.secondary
                            })
                            .bg(if self.theme_menu {
                                theme.accent_soft
                            } else {
                                theme.titlebar
                            })
                            .hover(move |style| style.bg(theme.card_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.on_action(Action::ToggleThemeMenu, window, cx)
                                }),
                            )
                            .child(
                                svg()
                                    .path(self.icon_path(
                                        "theme",
                                        match self.theme_mode {
                                            ThemeMode::System => "system",
                                            ThemeMode::Light => "light",
                                            ThemeMode::Dark => "dark",
                                        },
                                    ))
                                    .w(px(16.))
                                    .h(px(16.))
                                    .text_color(if self.theme_menu {
                                        theme.accent
                                    } else {
                                        theme.secondary
                                    }),
                            ),
                    )
                    .child(self.window_button("min", "—", false, theme, cx, |window| {
                        window.minimize_window()
                    }))
                    .child(self.window_button("max", "□", false, theme, cx, |window| {
                        window.zoom_window()
                    }))
                    .child(self.window_button("close", "✕", true, theme, cx, |_| {})),
            )
    }

    fn window_button(
        &self,
        id: &'static str,
        _glyph: &'static str,
        close: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Window) + 'static,
    ) -> Stateful<Div> {
        let hover = if close {
            theme.danger
        } else {
            theme.card_hover
        };
        div()
            .id(SharedString::from(format!("window-{id}")))
            .flex()
            .items_center()
            .justify_center()
            .w(px(46.))
            .h(px(48.))
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(theme.secondary)
            .hover(move |style| {
                style
                    .bg(hover)
                    .text_color(if close { rgb(0xffffff) } else { theme.text })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if close {
                        this.on_action(Action::Quit, window, cx);
                    } else {
                        action(window);
                    }
                }),
            )
            .child(
                svg()
                    .path(self.icon_path("window", id))
                    .w(px(10.))
                    .h(px(10.))
                    .text_color(theme.secondary),
            )
    }

    fn render_sidebar(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let running = self.running_count();
        let mut nav = div().flex().flex_col().flex_1().px_3().pt_2();
        nav = nav.child(self.nav_group("工作台", theme));
        nav = nav.child(self.nav_item("overview", "⌂", "概览", Page::Overview, theme, cx));
        nav = nav.child(self.nav_item_count(
            "instances",
            "▤",
            "实例",
            Page::Instances,
            running,
            theme,
            cx,
        ));
        nav = nav.child(self.nav_group("浏览器环境", theme));
        nav = nav.child(self.nav_item(
            "environments",
            "▦",
            "环境模板",
            Page::Environments,
            theme,
            cx,
        ));
        nav = nav.child(self.nav_item("runtimes", "◎", "浏览器", Page::Runtimes, theme, cx));
        nav = nav.child(self.nav_item("network", "⇄", "网络与代理", Page::Network, theme, cx));
        nav = nav.child(self.nav_item("plugins", "⬒", "插件", Page::Plugins, theme, cx));
        nav = nav.child(self.nav_group("智能与系统", theme));
        nav = nav.child(self.nav_item("mcp", "▣", "MCP", Page::Mcp, theme, cx));
        nav = nav.child(self.nav_item_dot(
            "system",
            "▭",
            "电脑控制",
            Page::System,
            self.snapshot.computer_use.enabled,
            theme,
            cx,
        ));
        nav = nav.child(self.nav_item("settings", "⚙", "设置", Page::Settings, theme, cx));
        nav = nav.child(div().flex_1());
        nav = nav.child(
            div()
                .px_3()
                .pb_4()
                .text_size(px(10.))
                .text_color(theme.muted)
                .child("YTray · Linux"),
        );
        div()
            .id("sidebar")
            .w(px(206.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(nav)
    }

    fn nav_group(&self, label: &str, theme: &Theme) -> Div {
        div()
            .px_3()
            .mt_4()
            .mb_1()
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme.muted)
            .child(label.to_string())
    }

    fn nav_item(
        &self,
        id: &'static str,
        _glyph: &'static str,
        label: &'static str,
        page: Page,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.nav_item_count(id, "", label, page, 0, theme, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn nav_item_count(
        &self,
        id: &'static str,
        _glyph: &'static str,
        label: &'static str,
        page: Page,
        badge: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.page == page;
        let accent = theme.accent;
        div()
            .id(SharedString::from(format!("nav-{id}")))
            .relative()
            .flex()
            .items_center()
            .gap_3()
            .h(px(44.))
            .px_3()
            .mb(px(2.))
            .rounded(px(8.))
            .cursor_pointer()
            .border_l(px(2.))
            .border_color(if selected { accent } else { theme.sidebar })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.sidebar
            })
            .text_color(if selected { accent } else { theme.secondary })
            .hover(move |style| {
                if selected {
                    style
                } else {
                    style.bg(theme.card_hover).text_color(theme.text)
                }
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.on_action(Action::OpenPage(page), window, cx)
                }),
            )
            .child(
                div().w(px(18.)).flex().items_center().child(
                    svg()
                        .path(self.icon_path("nav", id))
                        .w(px(17.))
                        .h(px(17.))
                        .text_color(if selected { accent } else { theme.secondary })
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.on_action(Action::OpenPage(page), window, cx)
                            }),
                        ),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .font_weight(if selected {
                        gpui::FontWeight::MEDIUM
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .child(label.to_string())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::OpenPage(page), window, cx)
                        }),
                    ),
            )
            .when(badge > 0, |row| {
                row.child(
                    div()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(theme.success_soft)
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme.success)
                        .child(badge.to_string()),
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn nav_item_dot(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        page: Page,
        dot: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let item = self.nav_item(id, glyph, label, page, theme, cx);
        if dot {
            item.child(div().w(px(7.)).h(px(7.)).rounded_full().bg(theme.success))
        } else {
            item
        }
    }

    fn icon_path(&self, group: &str, name: &str) -> SharedString {
        SharedString::from(
            super::icons::path(&self.data_dir, group, name)
                .to_string_lossy()
                .to_string(),
        )
    }

    fn render_main(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let content = match self.page {
            Page::Overview => self.render_overview(theme, cx).into_any_element(),
            Page::Instances => self.render_instances(theme, cx).into_any_element(),
            Page::Environments => self.render_environments(theme, cx).into_any_element(),
            Page::Runtimes => self.render_runtimes(theme, cx).into_any_element(),
            Page::Network => self.render_network(theme, cx).into_any_element(),
            Page::Plugins => self.render_plugins(theme, cx).into_any_element(),
            Page::Mcp => self.render_mcp(theme, cx).into_any_element(),
            Page::System => self.render_system(theme, cx).into_any_element(),
            Page::Settings => self.render_settings(theme, cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .bg(theme.bg)
            .child(content)
    }

    fn render_page_header(
        &self,
        title: String,
        subtitle: String,
        actions: Div,
        theme: &Theme,
    ) -> Div {
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap_4()
            .mb_5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .line_height(px(32.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(px(12.))
                            .text_color(theme.secondary)
                            .child(subtitle),
                    ),
            )
            .child(actions)
    }

    fn render_overview(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let running = self.running_instances();
        let header = self.render_page_header(
            Page::Overview.title().to_string(),
            Page::Overview.subtitle().to_string(),
            div(),
            theme,
        );
        let status_line = div()
            .flex()
            .items_center()
            .gap_2()
            .mb_4()
            .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(theme.success))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("{} 个实例运行中", running.len())),
            );
        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap_4()
            .child(self.running_table(&running, theme, cx))
            .child(self.recent_table(theme, cx));
        let body = div()
            .flex()
            .items_start()
            .gap_4()
            .flex_1()
            .min_h(px(0.))
            .child(left)
            .child(
                div()
                    .w(px(345.))
                    .flex_shrink_0()
                    .child(self.quick_launch_card(theme, cx)),
            );
        div()
            .id("overview-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(status_line)
            .child(body)
    }

    fn running_table(
        &self,
        running: &[&BrowserInstance],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .mb_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("运行中的实例"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.muted)
                            .child("· 独立用户目录与调试端口"),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.secondary)
                    .child(format!("共 {} 个实例", running.len())),
            );
        let mut table = div().flex().flex_col();
        table = table.child(self.table_header(
            &[
                ("浏览器", 54.),
                ("实例", 70.),
                ("页面标题 / 地址", 0.),
                ("网络模式", 86.),
                ("调试端口", 72.),
                ("运行时长", 64.),
                ("操作", 118.),
            ],
            theme,
        ));
        if running.is_empty() {
            table =
                table.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .h(px(150.))
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("暂无运行中的隔离实例"),
                        )
                        .child(div().text_size(px(11.5)).text_color(theme.muted).child(
                            "在右侧选择直连或 HTTP 代理，点击「启动实例」创建互不串号的环境",
                        )),
                );
        }
        for instance in running {
            table = table.child(self.running_row(instance, theme, cx));
        }
        self.panel(theme).child(header).child(table)
    }

    fn running_row(
        &self,
        instance: &BrowserInstance,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (network, address) = network_label(instance);
        div()
            .id(SharedString::from(format!("running-{}", instance.id)))
            .flex()
            .items_center()
            .h(px(62.))
            .border_t_1()
            .border_color(theme.border)
            .hover(move |style| style.bg(theme.card_hover))
            .child(cell(54., self.browser_mark()))
            .child(cell(70., self.badge(instance)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .pr_2()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(instance.name.clone()),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .truncate()
                            .child(page_url(instance)),
                    ),
            )
            .child(
                div()
                    .w(px(86.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.secondary)
                            .child(network),
                    )
                    .when(!address.is_empty(), |column| {
                        column.child(
                            div()
                                .text_size(px(9.5))
                                .text_color(theme.muted)
                                .truncate()
                                .child(address),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(72.))
                    .flex_shrink_0()
                    .font_family(theme.mono())
                    .text_size(px(10.5))
                    .text_color(theme.secondary)
                    .child(format!(":{}", instance.debug_port)),
            )
            .child(
                div()
                    .w(px(64.))
                    .flex_shrink_0()
                    .font_family(theme.mono())
                    .text_size(px(10.5))
                    .text_color(theme.secondary)
                    .child(duration_label(instance)),
            )
            .child(
                div()
                    .w(px(118.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .child(self.compact_button(
                        &format!("focus-{}", instance.id),
                        "聚焦",
                        false,
                        Action::Focus(instance.id),
                        theme,
                        cx,
                    ))
                    .child(self.compact_button(
                        &format!("stop-{}", instance.id),
                        "停止",
                        true,
                        Action::Stop(instance.id),
                        theme,
                        cx,
                    )),
            )
    }

    fn recent_table(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let history = self.history_instances();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .mb_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("最近可恢复会话"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.muted)
                            .child("· 完整保留原 Cookie、登录态与代理配置"),
                    ),
            )
            .child(self.compact_button(
                "clear-history",
                "清除全部",
                false,
                Action::ClearHistory,
                theme,
                cx,
            ));
        let mut table = div().flex().flex_col();
        table = table.child(self.table_header(
            &[
                ("上次活跃", 70.),
                ("浏览器", 54.),
                ("实例", 64.),
                ("最后页面 / 地址", 0.),
                ("网络路径", 80.),
                ("调试端口", 70.),
                ("操作", 76.),
            ],
            theme,
        ));
        if history.is_empty() {
            table = table.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(56.))
                    .text_size(px(11.5))
                    .text_color(theme.muted)
                    .child("ⓘ")
                    .child("暂无最近会话，关闭后的实例身份会自动归档在这里以便一键恢复"),
            );
        }
        for instance in history.iter().take(4) {
            table = table.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(50.))
                    .border_t_1()
                    .border_color(theme.border)
                    .child(cell(70., text_muted(relative_time(instance), theme)))
                    .child(cell(54., self.browser_mark()))
                    .child(cell(64., self.badge(instance)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .pr_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(instance.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted)
                                    .truncate()
                                    .child(page_url(instance)),
                            ),
                    )
                    .child(cell(80., text_muted(proxy_badge(instance), theme)))
                    .child(cell(
                        70.,
                        text_muted(format!(":{}", instance.debug_port), theme),
                    ))
                    .child(cell(
                        76.,
                        self.compact_button(
                            &format!("restore-{}", instance.id),
                            "恢复",
                            true,
                            Action::Restore(instance.id),
                            theme,
                            cx,
                        ),
                    )),
            );
        }
        self.panel(theme).child(header).child(table)
    }

    fn quick_launch_card(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let runtime = self
            .snapshot
            .runtimes
            .iter()
            .find(|runtime| Some(runtime.id) == self.snapshot.settings.default_runtime_id)
            .or_else(|| {
                self.snapshot
                    .runtimes
                    .iter()
                    .find(|runtime| runtime.is_executable())
            });
        let proxy_ready = !self.snapshot.settings.proxy_server.trim().is_empty();
        let runtime_label = runtime
            .map(|runtime| format!("{}  {}", runtime.display_title(), runtime.version_label()))
            .unwrap_or_else(|| "未发现浏览器".into());
        let mut card = self
            .panel(theme)
            .child(
                div()
                    .mb_4()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("新建实例"),
            )
            .child(self.label("浏览器", theme))
            .child(
                div()
                    .id("quick-runtime")
                    .mt_1()
                    .mb_3()
                    .h(px(42.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.input)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.on_action(Action::CycleQuickRuntime, window, cx)
                        }),
                    )
                    .child(self.browser_mark())
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .truncate()
                            .child(runtime_label),
                    )
                    .child(div().text_size(px(10.)).text_color(theme.muted).child("▾")),
            )
            .child(self.label("网络", theme))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mt_1()
                    .mb_3()
                    .child(self.network_choice(
                        "direct",
                        "直连",
                        "无代理",
                        !self.quick_use_proxy,
                        Action::SelectQuickProxy(false),
                        theme,
                        cx,
                    ))
                    .child(self.network_choice(
                        "proxied",
                        "HTTP 代理",
                        if proxy_ready {
                            self.snapshot.settings.proxy_server.clone()
                        } else {
                            "未配置".into()
                        },
                        self.quick_use_proxy,
                        Action::SelectQuickProxy(true),
                        theme,
                        cx,
                    )),
            )
            .child(self.label("启动地址", theme))
            .child(self.text_field_box(
                "quick-url",
                &self.quick_url,
                Field::QuickUrl,
                38.,
                theme,
                cx,
            ))
            .child(div().mt_4().child(self.button(
                "quick-start",
                "启动实例",
                true,
                Action::QuickLaunch(self.quick_use_proxy),
                theme,
                cx,
            )))
            .child(div().mt_2().child(self.button(
                "quick-wizard",
                "自定义向导…",
                false,
                Action::NewDialog,
                theme,
                cx,
            )));
        if !proxy_ready {
            card = card.child(
                div()
                    .mt_2()
                    .text_size(px(10.))
                    .text_color(theme.muted)
                    .child("在「网络与代理」页保存预设后可选择代理启动"),
            );
        }
        card
    }

    #[allow(clippy::too_many_arguments)]
    fn network_choice(
        &self,
        id: &'static str,
        title: &'static str,
        detail: impl Into<SharedString>,
        selected: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let detail = detail.into();
        div()
            .id(SharedString::from(format!("network-{id}")))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.input
            })
            .cursor_pointer()
            .on_click(
                cx.listener(move |this, _, window, cx| this.on_action(action.clone(), window, cx)),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if selected { theme.accent } else { theme.text })
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme.muted)
                    .truncate()
                    .child(detail),
            )
    }

    fn render_instances(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let running = self.running_instances();
        let history = self.history_instances();
        let header = self.render_page_header(
            Page::Instances.title().to_string(),
            Page::Instances.subtitle().to_string(),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(self.count_pill(format!("{} 运行中", running.len()), theme.success, theme))
                .child(self.count_pill(format!("{} 历史", history.len()), theme.secondary, theme))
                .child(self.button(
                    "new-instance",
                    "新建实例",
                    true,
                    Action::NewDialog,
                    theme,
                    cx,
                )),
            theme,
        );
        let filters = div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.filter_button("全部", 0, theme, cx))
            .child(self.filter_button("运行中", 1, theme, cx))
            .child(self.filter_button("历史", 2, theme, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .ml_2()
                    .w(px(250.))
                    .h(px(32.))
                    .px_3()
                    .rounded_md()
                    .border_1()
                    .border_color(if self.focus == Some(Field::Search) {
                        theme.accent
                    } else {
                        theme.border
                    })
                    .bg(theme.input)
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.on_action(Action::SelectSearch, window, cx)
                        }),
                    )
                    .child(div().text_size(px(11.)).text_color(theme.muted).child("⌕"))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .text_color(if self.search.is_empty() {
                                theme.muted
                            } else {
                                theme.text
                            })
                            .truncate()
                            .child(if self.search.is_empty() {
                                "搜索标题或地址".to_string()
                            } else {
                                self.search.clone()
                            }),
                    ),
            );
        let list = if self.instance_filter == 2 {
            self.history_list(&history, theme, cx)
        } else if self.instance_filter == 1 {
            self.running_list(&running, theme, cx)
        } else {
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(self.running_list(&running, theme, cx))
                .child(self.history_list(&history, theme, cx))
        };
        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .gap_3()
            .child(filters)
            .child(
                div()
                    .id("instances-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(list),
            );
        let detail = self.render_instance_detail(theme, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .flex_1()
                    .min_h(px(0.))
                    .child(left)
                    .child(div().w(px(360.)).flex_shrink_0().child(detail)),
            )
    }

    fn filter_button(
        &self,
        label: &'static str,
        index: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.instance_filter == index;
        div()
            .id(SharedString::from(format!("filter-{index}")))
            .flex()
            .items_center()
            .justify_center()
            .h(px(32.))
            .px_4()
            .rounded_md()
            .cursor_pointer()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.input
            })
            .text_size(px(11.5))
            .font_weight(if selected {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(if selected {
                theme.accent
            } else {
                theme.secondary
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.on_action(Action::SelectInstanceFilter(index), window, cx)
                }),
            )
            .child(label.to_string())
    }

    fn running_list(
        &self,
        running: &[&BrowserInstance],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let filtered: Vec<&&BrowserInstance> = running
            .iter()
            .filter(|instance| self.matches_search(instance))
            .collect();
        let mut list = div().flex().flex_col().gap_2();
        list = list.child(
            div().flex().items_center().justify_between().mb_1().child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("运行中（{}）", filtered.len())),
            ),
        );
        if filtered.is_empty() {
            list = list.child(self.empty_panel("暂无运行中的浏览器实例", theme));
        }
        for instance in filtered {
            list = list.child(self.instance_row(instance, true, theme, cx));
        }
        list
    }

    fn history_list(
        &self,
        history: &[&BrowserInstance],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let filtered: Vec<&&BrowserInstance> = history
            .iter()
            .filter(|instance| self.matches_search(instance))
            .collect();
        let mut list = div().flex().flex_col().gap_2();
        list = list.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mb_1()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("历史（{}）", filtered.len())),
                )
                .child(self.compact_button(
                    "clear-all",
                    "清理全部",
                    false,
                    Action::ClearHistory,
                    theme,
                    cx,
                )),
        );
        if filtered.is_empty() {
            list = list.child(self.empty_panel("暂无历史实例", theme));
        }
        for instance in filtered {
            list = list.child(self.instance_row(instance, false, theme, cx));
        }
        list
    }

    fn matches_search(&self, instance: &BrowserInstance) -> bool {
        let query = self.search.trim().to_lowercase();
        query.is_empty()
            || instance.name.to_lowercase().contains(&query)
            || page_url(instance).to_lowercase().contains(&query)
    }

    fn instance_row(
        &self,
        instance: &BrowserInstance,
        running: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected_instance == Some(instance.id);
        let (network, address) = network_label(instance);
        let id = instance.id;
        let mut row = div()
            .id(SharedString::from(format!("instance-row-{}", instance.id)))
            .flex()
            .items_center()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.card
            })
            .cursor_pointer()
            .hover(move |style| {
                if selected {
                    style
                } else {
                    style.bg(theme.card_hover)
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.on_action(Action::SelectInstance(id), window, cx)
                }),
            )
            .child(self.browser_mark_large())
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(instance.name.clone()),
                            )
                            .child(self.badge(instance))
                            .child(self.pill(
                                if running { "运行中" } else { "已停止" }.to_string(),
                                if running { theme.success } else { theme.muted },
                                theme,
                            )),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(11.5))
                            .truncate()
                            .child(page_title(instance)),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted)
                            .truncate()
                            .child(page_url(instance)),
                    ),
            )
            .child(
                div()
                    .w(px(92.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.secondary)
                            .child(network),
                    )
                    .when(!address.is_empty(), |column| {
                        column.child(
                            div()
                                .text_size(px(9.5))
                                .text_color(theme.muted)
                                .truncate()
                                .child(address),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(78.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_family(theme.mono())
                            .text_size(px(10.5))
                            .child(format!(":{}", instance.debug_port)),
                    )
                    .when(running, |column| {
                        column.child(
                            div()
                                .text_size(px(9.5))
                                .text_color(theme.muted)
                                .child(format!("PID {}", instance.process_id)),
                        )
                    }),
            );
        row = if running {
            row.child(
                div()
                    .flex()
                    .gap_1()
                    .child(self.compact_button(
                        &format!("focus-card-{}", instance.id),
                        "聚焦",
                        false,
                        Action::Focus(instance.id),
                        theme,
                        cx,
                    ))
                    .child(self.compact_button(
                        &format!("stop-card-{}", instance.id),
                        "停止",
                        true,
                        Action::Stop(instance.id),
                        theme,
                        cx,
                    )),
            )
        } else {
            row.child(
                div()
                    .flex()
                    .gap_1()
                    .child(self.compact_button(
                        &format!("restore-card-{}", instance.id),
                        "恢复",
                        true,
                        Action::Restore(instance.id),
                        theme,
                        cx,
                    ))
                    .child(self.compact_button(
                        &format!("delete-card-{}", instance.id),
                        "删除",
                        false,
                        Action::DeleteInstance(instance.id),
                        theme,
                        cx,
                    )),
            )
        };
        row
    }

    fn render_instance_detail(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Some(instance) = self.selected_instance.and_then(|id| {
            self.snapshot
                .instances
                .iter()
                .find(|instance| instance.id == id)
        }) else {
            return self
                .panel(theme)
                .h(px(260.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .text_size(px(11.5))
                .text_color(theme.muted)
                .child("选择一个实例查看详情");
        };
        let running = instance.status == InstanceStatus::Running;
        let mut card = self
            .panel(theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .mb_3()
                    .child(self.browser_mark_large())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(instance.name.clone()),
                            )
                            .child(div().text_size(px(10.5)).text_color(theme.muted).child(
                                format!("{} · {}", instance.runtime_name, instance.runtime_version),
                            )),
                    )
                    .child(self.badge(instance)),
            )
            .child(
                div()
                    .w_full()
                    .h(px(150.))
                    .rounded_lg()
                    .bg(theme.muted_bg)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.thumbnail(instance, 334., 148., theme)),
            );
        card = card
            .child(detail_row("浏览器", instance.runtime_name.clone(), theme))
            .child(detail_row("实例名称", instance.name.clone(), theme))
            .child(detail_row(
                "AppUserModelID",
                format!("Profile {}", instance.dock_badge),
                theme,
            ))
            .child(detail_row(
                "用户数据目录",
                instance.profile_path.display().to_string(),
                theme,
            ))
            .child(detail_row(
                "调试端口",
                format!("127.0.0.1:{}", instance.debug_port),
                theme,
            ))
            .child(detail_row("代理", proxy_detail(instance), theme))
            .child(detail_row(
                "插件",
                format!("{} 个", instance.plugin_ids.len()),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mt_4()
                    .child(self.small_action(
                        &format!("detail-focus-{}", instance.id),
                        "聚焦窗口",
                        running,
                        Action::Focus(instance.id),
                        theme,
                        cx,
                    ))
                    .child(self.small_action(
                        &format!("detail-capture-{}", instance.id),
                        "截图",
                        running,
                        Action::Capture(instance.id),
                        theme,
                        cx,
                    ))
                    .child(self.small_action(
                        &format!("detail-dir-{}", instance.id),
                        "打开目录",
                        true,
                        Action::OpenInstanceDir(instance.id),
                        theme,
                        cx,
                    )),
            );
        card
    }

    fn render_settings(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let header = self.render_page_header(
            Page::Settings.title().to_string(),
            Page::Settings.subtitle().to_string(),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(self.button(
                    "reset-settings",
                    "重置默认",
                    false,
                    Action::ResetSettings,
                    theme,
                    cx,
                ))
                .child(self.button(
                    "save-settings",
                    "保存设置",
                    true,
                    Action::SaveSettings,
                    theme,
                    cx,
                )),
            theme,
        );
        let system = self.section(
            "系统与桌面驻留",
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.setting_toggle(
                    "开机自动启动",
                    "登录 Linux 桌面后写入 XDG autostart，不自动拉起浏览器实例。",
                    self.snapshot.autostart,
                    Action::ToggleAutostart,
                    theme,
                    cx,
                ))
                .child(self.setting_toggle(
                    "自动检测应用与插件更新",
                    "后台静默检查新版本并在标题栏提示，不会自动重启浏览器。",
                    self.snapshot.settings.check_for_app_updates,
                    Action::ToggleAutoUpdate,
                    theme,
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.muted)
                        .child("屏幕边缘悬浮条与小组件为 Windows 专属，Linux 版本不提供。"),
                ),
            theme,
        );
        let appearance = self.section(
            "界面外观主题",
            div()
                .flex()
                .gap_2()
                .children((0..3).map(|index| self.theme_choice(index, theme, cx))),
            theme,
        );
        let launch = self.section(
            "默认启动参数与命令行 Flags",
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("默认起始地址", theme))
                                .child(self.text_field_box(
                                    "home-url",
                                    &self.settings.home_url,
                                    Field::SettingsHomeUrl,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .w(px(150.))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .child(self.label("基准调试端口", theme))
                                        .child(
                                            div()
                                                .text_size(px(9.5))
                                                .text_color(theme.accent)
                                                .child("自动避让"),
                                        ),
                                )
                                .child(self.text_field_box(
                                    "debug-port",
                                    &self.settings.debug_port,
                                    Field::SettingsPort,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(self.label("附加 Chrome 命令行参数（每行一个）", theme))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.accent)
                                .child("填入推荐参数"),
                        ),
                )
                .child(self.text_area(
                    "settings-flags",
                    &self.settings.flags,
                    Field::SettingsFlags,
                    112.,
                    theme,
                    cx,
                )),
            theme,
        );
        let isolation = self.section_badge(
            "隔离实例默认行为",
            "全局默认",
            div()
                .flex()
                .flex_col()
                .children([
                    self.setting_toggle(
                        "允许 Yakit 自动确认配对",
                        "仅自动批准当前 YTray 启动或恢复的实例。",
                        self.settings.auto_yakit,
                        Action::ToggleAutoYakit,
                        theme,
                        cx,
                    ),
                    self.setting_toggle(
                        "独立身份主题色（A / B / C / D）",
                        "为每个新建 Profile 自动注入高辨识度浏览器顶栏色彩。",
                        self.settings.colorize,
                        Action::ToggleColorize,
                        theme,
                        cx,
                    ),
                    self.setting_toggle(
                        "限制 WebRTC 非代理 UDP 泄漏",
                        "防止挂代理测试时通过 WebRTC 暴露真实内网或出口 IP。",
                        self.settings.webrtc,
                        Action::ToggleWebRtc,
                        theme,
                        cx,
                    ),
                    self.setting_toggle(
                        "忽略 HTTPS 证书校验错误",
                        "自动放行自签名证书与本地抓包中间人证书。",
                        self.settings.ignore_certificate_errors,
                        Action::ToggleCertificate,
                        theme,
                        cx,
                    ),
                    self.setting_toggle(
                        "屏蔽浏览器桌面通知弹窗",
                        "禁止被测站点请求或弹出系统级通知。",
                        self.settings.disable_notifications,
                        Action::ToggleNotifications,
                        theme,
                        cx,
                    ),
                    self.setting_toggle(
                        "启用测试模式（--test-type）",
                        "隐藏 Chrome 顶部「不受支持的命令行标记」警告横幅。",
                        self.settings.use_test_type,
                        Action::ToggleTestType,
                        theme,
                        cx,
                    ),
                ])
                .child(
                    div()
                        .mt_2()
                        .text_size(px(10.5))
                        .text_color(theme.muted)
                        .child("这些开关作为新建实例和快速启动的默认值。"),
                ),
            theme,
        );
        div()
            .id("settings-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .gap_4()
                            .child(system)
                            .child(appearance)
                            .child(launch),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(496.))
                            .flex_shrink_0()
                            .child(isolation),
                    ),
            )
    }

    fn theme_choice(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let mode = ThemeMode::from_index(index);
        let selected = self.theme_mode == mode;
        let icon = match mode {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        };
        div()
            .id(SharedString::from(format!("theme-choice-{index}")))
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .flex_1()
            .h(px(74.))
            .rounded_md()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.input
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.on_action(Action::SelectTheme(index), window, cx)
                }),
            )
            .child(
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { theme.accent } else { theme.muted })
                    .p(px(2.))
                    .child(div().size_full().rounded_full().bg(if selected {
                        theme.accent
                    } else {
                        theme.input
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::SelectTheme(index), window, cx)
                        }),
                    ),
            )
            .child(
                svg()
                    .path(self.icon_path("theme", icon))
                    .w(px(18.))
                    .h(px(18.))
                    .text_color(if selected {
                        theme.accent
                    } else {
                        theme.secondary
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::SelectTheme(index), window, cx)
                        }),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(mode.label())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::SelectTheme(index), window, cx)
                        }),
                    ),
            )
    }

    fn setting_toggle(
        &self,
        title: &'static str,
        subtitle: &'static str,
        on: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap_3()
            .py(px(7.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .child(subtitle),
                    ),
            )
            .child(self.toggle_control(on, action, theme, cx))
    }

    fn render_runtimes(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let header = self.render_page_header(
            Page::Runtimes.title().to_string(),
            Page::Runtimes.subtitle().to_string(),
            div()
                .flex()
                .gap_2()
                .child(self.button(
                    "scan-runtimes",
                    "重新扫描本机",
                    false,
                    Action::ScanRuntimes,
                    theme,
                    cx,
                ))
                .child(self.button(
                    "add-runtime-page",
                    "添加本地浏览器…",
                    false,
                    Action::AddRuntime,
                    theme,
                    cx,
                )),
            theme,
        );
        let mut list = div().flex().flex_col();
        if self.snapshot.runtimes.is_empty() {
            list = list.child(self.empty_panel("未发现可用浏览器", theme));
        }
        for runtime in &self.snapshot.runtimes {
            let selected = Some(runtime.id) == self.snapshot.settings.default_runtime_id;
            list = list.child(self.runtime_row(runtime, selected, theme, cx));
        }
        let add = div()
            .flex()
            .items_end()
            .gap_2()
            .mt_3()
            .child(div().flex_1().child(self.text_field_box(
                "runtime-path",
                &self.settings.runtime_path,
                Field::RuntimePath,
                36.,
                theme,
                cx,
            )))
            .child(self.button(
                "add-runtime",
                "添加路径",
                true,
                Action::AddRuntime,
                theme,
                cx,
            ));
        div()
            .id("runtimes-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(self.panel(theme).child(list).child(add))
    }

    fn runtime_row(
        &self,
        runtime: &BrowserRuntime,
        selected: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("runtime-{}", runtime.id)))
            .flex()
            .items_center()
            .gap_3()
            .py_3()
            .border_t_1()
            .border_color(theme.border)
            .child(self.browser_mark_large())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(runtime.display_title().to_string()),
                            )
                            .when(selected, |row| {
                                row.child(self.pill("当前默认".into(), theme.accent, theme))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .truncate()
                            .child(format!(
                                "{} · {} · {}",
                                runtime.source.title(),
                                runtime.version_label(),
                                runtime.executable_path.display()
                            )),
                    ),
            )
            .child(self.compact_button(
                &format!("use-runtime-{}", runtime.id),
                "以此启动",
                selected,
                Action::SelectRuntime(runtime.id),
                theme,
                cx,
            ))
            .child(self.compact_button(
                &format!("remove-runtime-{}", runtime.id),
                "移除",
                false,
                Action::RemoveRuntime(runtime.id),
                theme,
                cx,
            ))
    }

    fn render_network(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let header = self.render_page_header(
            Page::Network.title().to_string(),
            Page::Network.subtitle().to_string(),
            div().child(self.button(
                "save-proxy",
                "保存当前代理",
                true,
                Action::SaveProxy,
                theme,
                cx,
            )),
            theme,
        );
        let form = self.section(
            "当前预设代理配置",
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(self.pill("HTTP".into(), theme.accent, theme))
                        .child(self.pill(
                            if self.snapshot.settings.proxy_server.trim().is_empty() {
                                "未配置".to_string()
                            } else {
                                self.snapshot.settings.proxy_server.clone()
                            },
                            theme.secondary,
                            theme,
                        )),
                )
                .child(self.label("代理地址（host:port 或 http://host:port）", theme))
                .child(self.text_field_box(
                    "proxy-server",
                    &self.settings.proxy_server,
                    Field::ProxyServer,
                    36.,
                    theme,
                    cx,
                ))
                .child(self.label("环境备注（可选）", theme))
                .child(self.text_field_box(
                    "proxy-remark",
                    &self.settings.proxy_remark,
                    Field::ProxyRemark,
                    36.,
                    theme,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .child(self.label("认证用户名（可选）", theme))
                                .child(self.text_field_box(
                                    "proxy-user",
                                    &self.settings.proxy_user,
                                    Field::ProxyUser,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(self.label("认证密码（可选）", theme))
                                .child(self.text_field_box(
                                    "proxy-pass",
                                    &self.settings.proxy_pass,
                                    Field::ProxyPass,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .mt_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.button(
                            "probe-proxy",
                            "保存代理",
                            false,
                            Action::SaveProxy,
                            theme,
                            cx,
                        ))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.muted)
                                .child("保存后可在运行中心选择 HTTP 代理启动"),
                        ),
                ),
            theme,
        );
        let mut presets = div().flex().flex_col().gap_2();
        if self.snapshot.presets.is_empty() {
            presets = presets.child(self.empty_panel("暂无保存的代理预设", theme));
        }
        for preset in self.snapshot.presets.iter().take(5) {
            presets = presets.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.input)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(preset.server.clone()),
                            )
                            .when(!preset.remark.is_empty(), |row| {
                                row.child(self.pill(preset.remark.clone(), theme.muted, theme))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(self.compact_button(
                                &format!("apply-preset-{}", preset.id),
                                "载入",
                                false,
                                Action::ApplyPreset(preset.id),
                                theme,
                                cx,
                            ))
                            .child(self.compact_button(
                                &format!("delete-preset-{}", preset.id),
                                "删除",
                                false,
                                Action::DeletePreset(preset.id),
                                theme,
                                cx,
                            )),
                    ),
            );
        }
        let right = self.section("常用代理预设库", presets, theme);
        div()
            .id("network-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(div().flex_1().min_w(px(0.)).child(form))
                    .child(div().w(px(340.)).flex_shrink_0().child(right)),
            )
    }

    fn render_plugins(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let header = self.render_page_header(
            Page::Plugins.title().to_string(),
            Page::Plugins.subtitle().to_string(),
            div().child(self.count_pill(
                format!("{} 个插件", self.snapshot.plugins.len()),
                theme.secondary,
                theme,
            )),
            theme,
        );
        let mut list = div().flex().flex_col();
        if self.snapshot.plugins.is_empty() {
            list = list.child(self.empty_panel(
                "尚未添加本地浏览器插件；导入已解压的扩展目录（含 manifest.json）",
                theme,
            ));
        }
        for plugin in &self.snapshot.plugins {
            list = list.child(self.plugin_row(plugin, theme, cx));
        }
        let add = div()
            .flex()
            .items_end()
            .gap_2()
            .mt_3()
            .child(div().flex_1().child(self.text_field_box(
                "plugin-path",
                &self.settings.plugin_path,
                Field::PluginPath,
                36.,
                theme,
                cx,
            )))
            .child(self.button("add-plugin", "添加插件", true, Action::AddPlugin, theme, cx));
        div()
            .id("plugins-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(self.panel(theme).child(list).child(add))
    }

    fn plugin_row(
        &self,
        plugin: &BrowserPlugin,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("plugin-{}", plugin.id)))
            .flex()
            .items_center()
            .gap_3()
            .py_3()
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(34.))
                    .h(px(34.))
                    .rounded_md()
                    .bg(theme.accent_soft)
                    .child(
                        svg()
                            .path(self.icon_path("nav", "plugins"))
                            .w(px(18.))
                            .h(px(18.))
                            .text_color(theme.accent),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(plugin.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .truncate()
                            .child(format!(
                                "v{} · manifest v{} · {}",
                                plugin.version,
                                plugin.manifest_version,
                                plugin.path.display()
                            )),
                    ),
            )
            .child(
                self.pill(
                    if plugin.enabled {
                        "默认加载"
                    } else {
                        "已停用"
                    }
                    .into(),
                    if plugin.enabled {
                        theme.success
                    } else {
                        theme.muted
                    },
                    theme,
                ),
            )
            .child(self.compact_button(
                &format!("toggle-plugin-{}", plugin.id),
                if plugin.enabled { "停用" } else { "启用" },
                false,
                Action::TogglePlugin(plugin.id),
                theme,
                cx,
            ))
            .child(self.compact_button(
                &format!("remove-plugin-{}", plugin.id),
                "移除",
                false,
                Action::RemovePlugin(plugin.id),
                theme,
                cx,
            ))
    }

    fn render_mcp(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let header = self.render_page_header(
            Page::Mcp.title().to_string(),
            Page::Mcp.subtitle().to_string(),
            div().child(self.count_pill(
                if self.snapshot.mcp.enabled {
                    "1 / 1 项服务运行中".into()
                } else {
                    "0 / 1 项服务运行中".into()
                },
                if self.snapshot.mcp.enabled {
                    theme.success
                } else {
                    theme.muted
                },
                theme,
            )),
            theme,
        );
        let endpoint = format!("http://127.0.0.1:{}/mcp", self.snapshot.mcp.port);
        let card = self.section(
            "YTray 实例编排 MCP",
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.secondary)
                                .child("列出浏览器与实例、创建独立身份环境、恢复历史、聚焦与停止实例。"),
                        )
                        .child(self.toggle_control(
                            self.snapshot.mcp.enabled,
                            Action::ToggleMcp,
                            theme,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .child(
                            div().w(px(120.)).child(self.text_field_box(
                                "mcp-port",
                                &self.settings.mcp_port,
                                Field::McpPort,
                                36.,
                                theme,
                                cx,
                            )),
                        )
                        .child(self.button(
                            "mcp-apply",
                            "应用端口",
                            false,
                            Action::RestartMcp,
                            theme,
                            cx,
                        ))
                        .child(self.button(
                            "mcp-copy",
                            "复制 MCP 配置",
                            true,
                            Action::CopyMcpConfig,
                            theme,
                            cx,
                        )),
                )
                .child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(theme.muted_bg)
                        .font_family(theme.mono())
                        .text_size(px(11.))
                        .text_color(theme.secondary)
                        .child(endpoint),
                )
                .child(self.tool_chips(
                    &[
                        "list_browser_runtimes",
                        "list_browser_instances",
                        "open_browser_instance",
                        "focus_browser_instance",
                        "stop_browser_instance",
                    ],
                    theme,
                ))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.muted)
                        .child("Linux 将实例编排与电脑控制合并为同一 HTTP MCP 服务；开启电脑控制后 tools/list 增加 8 个 desktop_* 工具。"),
                ),
            theme,
        );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(card)
    }

    fn tool_chips(&self, tools: &[&str], theme: &Theme) -> Div {
        let mut row = div().flex().flex_wrap().gap_2();
        for tool in tools {
            row = row.child(
                div()
                    .px_2()
                    .py(px(3.))
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.card)
                    .font_family(theme.mono())
                    .text_size(px(9.5))
                    .text_color(theme.secondary)
                    .child(tool.to_string()),
            );
        }
        row
    }

    fn render_system(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let header = self.render_page_header(
            Page::System.title().to_string(),
            Page::System.subtitle().to_string(),
            div()
                .flex()
                .gap_2()
                .child(self.count_pill(
                    format!("会话 {}", self.snapshot.session),
                    theme.secondary,
                    theme,
                ))
                .child(self.button(
                    "authorize-system",
                    "授权开启",
                    true,
                    Action::ToggleComputerUse,
                    theme,
                    cx,
                )),
            theme,
        );
        let status = self.section(
            "授权与能力",
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.setting_toggle(
                    "启用桌面级电脑控制",
                    "通过 MCP 暴露窗口枚举、截图、点击、文本输入与滚轮。",
                    self.snapshot.computer_use.enabled,
                    Action::ToggleComputerUse,
                    theme,
                    cx,
                ))
                .child(self.label("输入后端", theme))
                .child(self.choice_row(
                    "input",
                    &["auto", "x11", "uinput", "ydotool"],
                    self.input_choice,
                    true,
                    theme,
                    cx,
                ))
                .child(self.label("截图后端", theme))
                .child(self.choice_row(
                    "screen",
                    &["auto", "portal", "x11"],
                    self.screen_choice,
                    false,
                    theme,
                    cx,
                ))
                .child(div().text_size(px(10.5)).text_color(theme.muted).child(
                    "Wayland 会话使用 portal 截图与 uinput 绝对指针；X11 使用 XGetImage 与 XTest。",
                )),
            theme,
        );
        let capabilities = self.section(
            "已允许的能力矩阵",
            div()
                .flex()
                .flex_col()
                .gap_2()
                .children(
                    [
                        "桌面窗口与应用发现",
                        "屏幕截图与像素坐标",
                        "元素与像素坐标点击",
                        "Unicode 文本与快捷键",
                        "滚轮与画面复核",
                    ]
                    .map(|item| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(theme.success).child("✓"))
                            .child(div().text_size(px(11.5)).child(item))
                    }),
                )
                .child(self.button(
                    "system-mcp-config",
                    "复制电脑控制配置",
                    false,
                    Action::CopyMcpConfig,
                    theme,
                    cx,
                )),
            theme,
        );
        div()
            .id("system-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(div().flex_1().min_w(px(0.)).child(status))
                    .child(div().w(px(360.)).flex_shrink_0().child(capabilities)),
            )
    }

    fn render_environments(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let header = self.render_page_header(
            Page::Environments.title().to_string(),
            Page::Environments.subtitle().to_string(),
            div().child(self.button(
                "new-environment",
                "新建模板",
                false,
                Action::NewTemplate,
                theme,
                cx,
            )),
            theme,
        );
        let mut list = div().flex().flex_col().gap_2();
        if self.snapshot.templates.is_empty() {
            list = list.child(self.empty_panel("尚未保存环境模板", theme));
        }
        for template in &self.snapshot.templates {
            let selected = self.selected_template == Some(template.id);
            let template_id = template.id;
            list = list.child(
                div()
                    .id(SharedString::from(format!("template-{}", template.id)))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected { theme.accent } else { theme.border })
                    .bg(if selected {
                        theme.accent_soft
                    } else {
                        theme.input
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::SelectTemplate(template_id), window, cx)
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(template.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .child(format!(
                                "{} · {} · {}×{}",
                                if template.region.is_empty() {
                                    "默认地区"
                                } else {
                                    &template.region
                                },
                                if template.language.is_empty() {
                                    "默认语言"
                                } else {
                                    &template.language
                                },
                                template.viewport_width,
                                template.viewport_height
                            )),
                    ),
            );
        }
        let editor = if self.selected_template.is_none()
            && self.template_form.name.trim().is_empty()
        {
            self.empty_panel(
                "选择左侧模板进行编辑，或点击「新建模板」创建语言、时区、视口与权限策略。",
                theme,
            )
        } else {
            let form = &self.template_form;
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("模板名称", theme))
                                .child(self.text_field_box(
                                    "template-name",
                                    &form.name,
                                    Field::TemplateName,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("地区", theme))
                                .child(self.text_field_box(
                                    "template-region",
                                    &form.region,
                                    Field::TemplateRegion,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("语言（--lang）", theme))
                                .child(self.text_field_box(
                                    "template-language",
                                    &form.language,
                                    Field::TemplateLanguage,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("时区（TZ）", theme))
                                .child(self.text_field_box(
                                    "template-timezone",
                                    &form.timezone,
                                    Field::TemplateTimezone,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("窗口宽度", theme))
                                .child(self.text_field_box(
                                    "template-width",
                                    &form.viewport_width,
                                    Field::TemplateViewportWidth,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(self.label("窗口高度", theme))
                                .child(self.text_field_box(
                                    "template-height",
                                    &form.viewport_height,
                                    Field::TemplateViewportHeight,
                                    36.,
                                    theme,
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.label("网站权限", theme))
                        .child(self.template_permission_row(
                            0,
                            "通知",
                            form.notifications,
                            theme,
                            cx,
                        ))
                        .child(self.template_permission_row(1, "定位", form.geolocation, theme, cx))
                        .child(self.template_permission_row(2, "摄像头", form.camera, theme, cx))
                        .child(self.template_permission_row(
                            3,
                            "麦克风",
                            form.microphone,
                            theme,
                            cx,
                        ))
                        .child(self.template_permission_row(
                            4,
                            "剪贴板",
                            form.clipboard,
                            theme,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when_some(form.id, |row, id| {
                            row.child(self.button(
                                "apply-template",
                                "应用为默认 (Ctrl+Enter)",
                                false,
                                Action::ApplyTemplate(id),
                                theme,
                                cx,
                            ))
                            .child(self.button(
                                "delete-template",
                                "删除",
                                false,
                                Action::DeleteTemplate(id),
                                theme,
                                cx,
                            ))
                        })
                        .child(self.button(
                            "save-template",
                            "保存模板 (Ctrl+S)",
                            true,
                            Action::SaveTemplate,
                            theme,
                            cx,
                        )),
                )
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px(px(26.))
            .py(px(20.))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .gap_4()
                    .child(
                        div()
                            .w(px(300.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!(
                                        "环境模板（{}）",
                                        self.snapshot.templates.len()
                                    )),
                            )
                            .child(list),
                    )
                    .child(
                        div()
                            .id("template-editor")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(editor),
                    ),
            )
    }

    fn template_permission_row(
        &self,
        index: usize,
        label: &'static str,
        allowed: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap_3()
            .py(px(7.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .child(if allowed {
                                "允许站点使用"
                            } else {
                                "拒绝站点使用"
                            }),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("template-permission-{index}")))
                    .w(px(34.))
                    .h(px(18.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if allowed { theme.accent } else { theme.border })
                    .p(px(2.))
                    .flex()
                    .cursor_pointer()
                    .when(allowed, |row| row.justify_end())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::ToggleTemplatePermission(index), window, cx)
                        }),
                    )
                    .child(div().w(px(14.)).h(px(14.)).rounded_full().bg(rgb(0xffffff))),
            )
    }

    fn render_status_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let running = self.running_count();
        let runtime = self
            .snapshot
            .runtimes
            .iter()
            .find(|runtime| Some(runtime.id) == self.snapshot.settings.default_runtime_id)
            .map(|runtime| format!("{} {}", runtime.display_title(), runtime.version_label()))
            .unwrap_or_else(|| "未配置浏览器".into());
        let proxy = if self.snapshot.settings.proxy_server.trim().is_empty() {
            "HTTP 代理 未配置".to_string()
        } else {
            format!("HTTP 代理 {}", self.snapshot.settings.proxy_server)
        };
        div()
            .h(px(38.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .bg(theme.titlebar)
            .border_t_1()
            .border_color(theme.border)
            .text_size(px(10.5))
            .text_color(theme.secondary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(theme.success))
                            .child(format!("运行环境正常 · {running} 个实例运行中")),
                    )
                    .child(div().text_color(theme.border).child("|"))
                    .child(runtime)
                    .child(div().text_color(theme.border).child("|"))
                    .child(format!("可用浏览器 {}", self.snapshot.runtimes.len()))
                    .child(div().text_color(theme.border).child("|"))
                    .child(format!("插件 {}", self.snapshot.plugins.len())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(proxy)
                    .child(div().text_color(theme.border).child("|"))
                    .child(format!(
                        "调试基址 127.0.0.1:{}",
                        self.snapshot.settings.debug_port
                    ))
                    .child(self.icon_button("logs", "▤", Action::OpenDataDir, theme, cx))
                    .child(self.icon_button(
                        "settings",
                        "⚙",
                        Action::OpenPage(Page::Settings),
                        theme,
                        cx,
                    )),
            )
    }

    fn render_theme_menu(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mut menu = div()
            .absolute()
            .top(px(52.))
            .right(px(140.))
            .w(px(178.))
            .p_2()
            .rounded_lg()
            .bg(theme.card)
            .border_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(10.))
                    .text_color(theme.muted)
                    .child("界面主题"),
            );
        for index in 0..3 {
            let mode = ThemeMode::from_index(index);
            let selected = self.theme_mode == mode;
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("theme-menu-{index}")))
                    .relative()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(30.))
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(if selected {
                        theme.accent_soft
                    } else {
                        theme.card
                    })
                    .text_size(px(11.5))
                    .text_color(if selected { theme.accent } else { theme.text })
                    .hover(move |style| style.bg(theme.card_hover))
                    .child(div().w(px(12.)).child(if selected { "✓" } else { "" }))
                    .child(mode.label())
                    .child(
                        div()
                            .id(SharedString::from(format!("theme-menu-hit-{index}")))
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.on_action(Action::SelectTheme(index), window, cx)
                                }),
                            ),
                    ),
            );
        }
        menu
    }

    fn render_update_popup(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let check = self.update.check.as_ref();
        let available = check.is_some_and(|check| check.available);
        let version = self
            .update
            .available_version()
            .unwrap_or(crate::VERSION)
            .to_string();
        let has_asset = check.and_then(|check| check.asset.as_ref()).is_some();
        let can_install = has_asset && crate::update::appimage_path().is_some();
        let (action, action_label, action_enabled) = match self.update.phase {
            UpdatePhase::Checking => (Action::CheckUpdate, "正在检查…", false),
            UpdatePhase::Downloading => (Action::InstallUpdate, "正在下载…", false),
            UpdatePhase::Ready => (Action::RestartUpdate, "立即重启", true),
            UpdatePhase::Available if can_install => (Action::InstallUpdate, "立即更新", true),
            UpdatePhase::Available => (Action::OpenUpdateDownload, "手动下载", true),
            UpdatePhase::Failed | UpdatePhase::UpToDate | UpdatePhase::Idle => {
                if self.update.phase == UpdatePhase::Failed && can_install {
                    (Action::InstallUpdate, "重试更新", true)
                } else {
                    (Action::CheckUpdate, "检查更新", true)
                }
            }
        };
        let notes = check
            .map(crate::update::release_notes_text)
            .unwrap_or_else(|| {
                if self.update.busy() {
                    "正在获取版本说明…".into()
                } else {
                    "检查更新后可查看当前版本说明。".into()
                }
            });
        let status_color = if self.update.error {
            theme.danger
        } else if available {
            theme.accent
        } else {
            theme.secondary
        };
        let last_check = self
            .update
            .last_check
            .clone()
            .map(|value| format!("上次检查：{value}"))
            .unwrap_or_else(|| "尚未检查更新".into());

        let header = div()
            .h(px(48.))
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(theme.accent)
                    .text_size(px(13.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("版本与更新中心"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.secondary)
                            .child("自动检测更新"),
                    )
                    .child(self.toggle_control(
                        self.snapshot.settings.check_for_app_updates,
                        Action::ToggleAutoUpdate,
                        theme,
                        cx,
                    )),
            );

        let mut action_button = div()
            .id("update-action")
            .h(px(30.))
            .px_3()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(if action_enabled {
                theme.accent
            } else {
                theme.border
            })
            .text_size(px(11.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(if action_enabled {
                theme.accent
            } else {
                theme.muted
            })
            .child(action_label);
        if action_enabled {
            action_button = action_button
                .cursor_pointer()
                .hover(move |style| style.bg(theme.accent_soft))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.on_action(action.clone(), window, cx)
                    }),
                );
        }

        let main_card = div()
            .mx(px(14.))
            .mt(px(12.))
            .rounded(px(9.))
            .overflow_hidden()
            .border_1()
            .border_color(if available {
                theme.accent
            } else {
                theme.border
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(58.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .bg(if available {
                        theme.accent_soft
                    } else {
                        theme.muted_bg
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(27.))
                            .h(px(27.))
                            .rounded(px(8.))
                            .bg(theme.accent)
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                            .child("Y"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(if available {
                                                theme.accent
                                            } else {
                                                theme.text
                                            })
                                            .child(format!("YTray v{version}")),
                                    )
                                    .when(available, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(theme.card)
                                                .text_size(px(9.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme.accent)
                                                .child("新版本"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .text_size(px(11.))
                                    .text_color(status_color)
                                    .truncate()
                                    .child(self.update.status.clone()),
                            ),
                    )
                    .child(action_button),
            )
            .child(
                div()
                    .id("update-notes-scroll")
                    .min_h(px(70.))
                    .max_h(px(150.))
                    .overflow_y_scroll()
                    .px_3()
                    .py_2()
                    .text_size(px(11.5))
                    .line_height(px(19.))
                    .text_color(theme.secondary)
                    .child(notes),
            )
            .child(
                div()
                    .h(px(38.))
                    .mx_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(10.))
                            .text_color(theme.muted)
                            .child(last_check),
                    )
                    .when(
                        check.and_then(|check| check.notes_url.as_ref()).is_some(),
                        |row| {
                            row.child(self.compact_button(
                                "update-notes",
                                "完整说明",
                                false,
                                Action::OpenUpdateNotes,
                                theme,
                                cx,
                            ))
                        },
                    )
                    .child(div().w(px(6.)))
                    .child(self.compact_button(
                        "update-download",
                        "手动下载",
                        false,
                        Action::OpenUpdateDownload,
                        theme,
                        cx,
                    )),
            );

        let mut progress = div().flex().flex_col();
        if let Some(value) = self.update.progress {
            let ratio = if value.total == 0 {
                0.0
            } else {
                (value.downloaded as f32 / value.total as f32).clamp(0.0, 1.0)
            };
            progress = progress
                .mx(px(14.))
                .mt(px(10.))
                .p_3()
                .rounded(px(9.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.card)
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("下载与校验"),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.muted)
                                .child(format!("{:.0}%", ratio * 100.0)),
                        ),
                )
                .child(
                    div()
                        .h(px(6.))
                        .w_full()
                        .rounded_full()
                        .bg(theme.muted_bg)
                        .child(
                            div()
                                .h(px(6.))
                                .w(px(400.0 * ratio))
                                .rounded_full()
                                .bg(theme.accent),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.secondary)
                        .child(self.update.status.clone()),
                );
        }

        let extension = div()
            .mx(px(14.))
            .mt(px(10.))
            .mb(px(14.))
            .p_3()
            .rounded(px(9.))
            .border_1()
            .border_color(theme.border)
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .w(px(27.))
                    .h(px(27.))
                    .rounded(px(8.))
                    .bg(theme.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child("Y"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Yakit Browser Agent"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.muted)
                            .child(format!(
                                "本地插件 {} 个 · 在「插件」页导入与管理",
                                self.snapshot.plugins.len()
                            )),
                    ),
            )
            .child(self.compact_button(
                "update-plugins",
                "管理插件",
                false,
                Action::OpenPage(Page::Plugins),
                theme,
                cx,
            ));

        div()
            .absolute()
            .top(px(54.))
            .left(px(184.))
            .w(px(428.))
            .max_h(px(650.))
            .rounded(px(12.))
            .overflow_hidden()
            .bg(theme.card)
            .border_1()
            .border_color(theme.window_border)
            .flex()
            .flex_col()
            .child(header)
            .child(main_card)
            .child(progress)
            .child(extension)
    }

    fn render_wizard(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Some(dialog) = self.dialog.clone() else {
            return div();
        };
        let panel = div()
            .w(px(740.))
            .h(px(590.))
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(theme.card)
            .border_1()
            .border_color(theme.window_border)
            .overflow_hidden()
            .child(self.wizard_header(theme, cx))
            .child(self.wizard_steps(&dialog, theme))
            .child(self.wizard_content(&dialog, theme, cx))
            .child(self.wizard_footer(&dialog, theme, cx));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.overlay())
            .child(panel)
    }

    fn wizard_header(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(44.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .bg(theme.titlebar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(21.))
                            .h(px(21.))
                            .rounded(px(6.))
                            .bg(theme.accent)
                            .text_color(rgb(0xffffff))
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("Y"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("自定义启动向导"),
                    ),
            )
            .child(
                div()
                    .id("wizard-close")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(34.))
                    .h(px(30.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(theme.secondary)
                    .hover(move |style| style.bg(theme.danger).text_color(rgb(0xffffff)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.on_action(Action::CloseOverlay, window, cx)
                        }),
                    )
                    .child("✕"),
            )
    }

    fn wizard_steps(&self, dialog: &super::NewDialog, theme: &Theme) -> Div {
        let steps = [
            ("运行时", "选择浏览器"),
            ("网络与参数", "代理与调试"),
            ("插件", "本地扩展"),
            ("确认", "启动实例"),
        ];
        let mut bar = div().flex().items_start();
        for (index, (title, subtitle)) in steps.iter().enumerate() {
            let active = index == dialog.step;
            let done = index < dialog.step;
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded_full()
                            .bg(if active || done {
                                theme.accent
                            } else {
                                theme.muted_bg
                            })
                            .border_1()
                            .border_color(if active || done {
                                theme.accent
                            } else {
                                theme.border
                            })
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if active || done {
                                rgb(0xffffff)
                            } else {
                                theme.muted
                            })
                            .child(if done {
                                "✓".to_string()
                            } else {
                                (index + 1).to_string()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(if active { theme.text } else { theme.secondary })
                                    .child(title.to_string()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted)
                                    .child(subtitle.to_string()),
                            ),
                    ),
            );
            if index < steps.len() - 1 {
                bar = bar.child(div().flex_1().h(px(1.5)).mt(px(13.)).mx_2().bg(
                    if index < dialog.step {
                        theme.accent
                    } else {
                        theme.border
                    },
                ));
            }
        }
        div()
            .px(px(26.))
            .pt(px(18.))
            .child(
                div()
                    .text_size(px(21.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("配置本次隔离实例"),
            )
            .child(
                div()
                    .mt_1()
                    .text_size(px(12.))
                    .text_color(theme.secondary)
                    .child("本次参数仅对当前实例独立生效，不会覆盖全局默认设置。"),
            )
            .child(div().mt(px(18.)).child(bar))
    }

    fn wizard_content(
        &mut self,
        dialog: &super::NewDialog,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let body = match dialog.step {
            0 => self.wizard_runtime_step(dialog, theme, cx),
            1 => self.wizard_network_step(dialog, theme, cx),
            2 => self.wizard_plugin_step(dialog, theme, cx),
            _ => self.wizard_review_step(dialog, theme),
        };
        div()
            .id("wizard-content")
            .flex_1()
            .min_h(px(0.))
            .mx(px(26.))
            .my_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.bg)
            .overflow_y_scroll()
            .child(body)
    }

    fn wizard_template_row(
        &self,
        index: usize,
        title: &str,
        detail: &str,
        selected: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("wizard-template-{index}")))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .h(px(36.))
            .rounded_md()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.input
            })
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.on_action(Action::SelectDialogTemplate(index), window, cx)
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme.muted)
                            .child(detail.to_string()),
                    ),
            )
            .child(
                div()
                    .w(px(14.))
                    .h(px(14.))
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { theme.accent } else { theme.border })
                    .p(px(3.))
                    .child(div().size_full().rounded_full().bg(if selected {
                        theme.accent
                    } else {
                        theme.input
                    })),
            )
    }

    fn wizard_runtime_step(
        &self,
        dialog: &super::NewDialog,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let runtimes: Vec<&BrowserRuntime> = self
            .snapshot
            .runtimes
            .iter()
            .filter(|runtime| runtime.is_executable())
            .collect();
        let mut list = div().flex().flex_col().gap_2();
        for (index, runtime) in runtimes.iter().enumerate() {
            let selected = index == dialog.runtime;
            list = list.child(
                div()
                    .id(SharedString::from(format!("wizard-runtime-{index}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected { theme.accent } else { theme.border })
                    .bg(if selected {
                        theme.accent_soft
                    } else {
                        theme.input
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(Action::SelectDialogRuntime(index), window, cx)
                        }),
                    )
                    .child(self.browser_mark())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(runtime.display_title().to_string()),
                            )
                            .child(div().text_size(px(10.)).text_color(theme.muted).child(
                                format!("{} · {}", runtime.version_label(), runtime.source.title()),
                            )),
                    )
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .rounded_full()
                            .border_1()
                            .border_color(if selected { theme.accent } else { theme.border })
                            .p(px(3.))
                            .child(div().size_full().rounded_full().bg(if selected {
                                theme.accent
                            } else {
                                theme.input
                            })),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.label("环境模板", theme))
            .child({
                let mut list = div().flex().flex_col().gap_1();
                list = list.child(self.wizard_template_row(
                    0,
                    "默认启动设置",
                    "语言、时区、视口与权限使用设置页的值",
                    dialog.template == 0,
                    theme,
                    cx,
                ));
                for (index, template) in self.snapshot.templates.iter().enumerate() {
                    list = list.child(self.wizard_template_row(
                        index + 1,
                        &template.name,
                        &format!(
                            "{} · {} · {}×{}",
                            template.language,
                            if template.timezone.is_empty() {
                                "系统时区"
                            } else {
                                template.timezone.as_str()
                            },
                            template.viewport_width,
                            template.viewport_height
                        ),
                        dialog.template == index + 1,
                        theme,
                        cx,
                    ));
                }
                if self.snapshot.templates.is_empty() {
                    list = list.child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted)
                            .child("还没有模板，可在「环境模板」页新建"),
                    );
                }
                list
            })
            .child(self.label("选择本次使用的浏览器", theme))
            .child(list)
            .child(self.label("本次实例数据", theme))
            .child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(theme.muted_bg)
                    .text_size(px(10.5))
                    .text_color(theme.secondary)
                    .child(format!(
                        "{}/profiles · 自动生成独立目录，不继承其他实例的 Cookie",
                        self.data_dir.display()
                    )),
            )
    }

    fn wizard_network_step(
        &self,
        dialog: &super::NewDialog,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let proxy_ready = !self.snapshot.settings.proxy_server.trim().is_empty();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.label("网络", theme))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.network_choice(
                        "wizard-direct",
                        "直连",
                        "无代理".to_string(),
                        dialog.proxy == 0,
                        Action::SelectDialogProxy(0),
                        theme,
                        cx,
                    ))
                    .child(self.network_choice(
                        "wizard-proxy",
                        "HTTP 代理",
                        if proxy_ready {
                            self.snapshot.settings.proxy_server.clone()
                        } else {
                            "未配置".into()
                        },
                        dialog.proxy == 1,
                        Action::SelectDialogProxy(1),
                        theme,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(self.label("启动地址", theme))
                            .child(self.text_field_box(
                                "wizard-url",
                                &dialog.url,
                                Field::DialogUrl,
                                36.,
                                theme,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .w(px(130.))
                            .flex_shrink_0()
                            .child(self.label("调试端口", theme))
                            .child(self.text_field_box(
                                "wizard-port",
                                &dialog.port,
                                Field::DialogPort,
                                36.,
                                theme,
                                cx,
                            )),
                    ),
            )
            .child(self.label("附加命令行参数（每行一个）", theme))
            .child(self.text_area(
                "wizard-flags",
                &dialog.flags,
                Field::DialogFlags,
                44.,
                theme,
                cx,
            ))
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (dialog.webrtc, "限制 WebRTC 暴露真实 IP"),
                        (dialog.ignore_certificate_errors, "忽略 HTTPS 证书错误"),
                        (dialog.disable_notifications, "屏蔽桌面通知弹窗"),
                        (dialog.use_test_type, "测试模式 (--test-type)"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (on, label))| {
                        div()
                            .id(SharedString::from(format!("wizard-option-{index}")))
                            .flex()
                            .items_center()
                            .gap_1()
                            .w(px(150.))
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .child(if on { "☑" } else { "☐" })
                            .child(label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.on_action(Action::ToggleDialogOption(index), window, cx)
                                }),
                            )
                    }),
                ),
            )
            .child(
                div()
                    .mt_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("启动隔离实例"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted)
                                    .child("独立 user-data-dir，不加载其他实例的插件与登录态。"),
                            ),
                    )
                    .child(self.toggle_control(dialog.isolated, Action::ToggleIsolated, theme, cx)),
            )
    }

    fn wizard_plugin_step(
        &self,
        dialog: &super::NewDialog,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col().gap_1();
        if self.snapshot.plugins.is_empty() {
            list = list.child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.muted)
                    .child("没有可用的本地插件；可先在「插件」页导入已解压扩展目录。"),
            );
        }
        for plugin in &self.snapshot.plugins {
            let plugin_id = plugin.id;
            let checked = dialog.plugin_ids.contains(&plugin_id);
            list =
                list.child(
                    div()
                        .id(SharedString::from(format!("wizard-plugin-{}", plugin.id)))
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |style| style.bg(theme.card_hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.on_action(Action::ToggleDialogPlugin(plugin_id), window, cx)
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .child(if checked { "☑" } else { "☐" }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(plugin.name.clone()),
                                )
                                .child(div().text_size(px(10.)).text_color(theme.muted).child(
                                    format!("v{} · {}", plugin.version, plugin.path.display()),
                                )),
                        ),
                );
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("选择本次加载的本地插件"),
            )
            .child(list)
    }

    fn wizard_review_step(&self, dialog: &super::NewDialog, theme: &Theme) -> Div {
        let runtime = self
            .snapshot
            .runtimes
            .iter()
            .filter(|runtime| runtime.is_executable())
            .nth(dialog.runtime);
        let mut grid = div().flex().flex_col();
        for (key, value) in [
            (
                "浏览器",
                runtime
                    .map(|runtime| {
                        format!(
                            "{} {} · {}",
                            runtime.display_title(),
                            runtime.version_label(),
                            runtime.source.title()
                        )
                    })
                    .unwrap_or_else(|| "未选择".into()),
            ),
            (
                "环境模板",
                dialog
                    .template
                    .checked_sub(1)
                    .and_then(|index| self.snapshot.templates.get(index))
                    .map(|template| template.name.clone())
                    .unwrap_or_else(|| "默认启动设置".into()),
            ),
            (
                "网络",
                if dialog.proxy == 0 {
                    "无代理直连".into()
                } else {
                    self.snapshot.settings.proxy_server.clone()
                },
            ),
            ("启动地址", dialog.url.clone()),
            ("调试端口", format!("127.0.0.1:{}", dialog.port)),
            ("插件", format!("{} 个", dialog.plugin_ids.len())),
            (
                "模式",
                if dialog.isolated {
                    "隔离实例".into()
                } else {
                    "独立 user-data-dir".into()
                },
            ),
        ] {
            grid = grid.child(
                div()
                    .flex()
                    .gap_3()
                    .py(px(6.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .w(px(90.))
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(theme.secondary)
                            .child(key),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .truncate()
                            .child(value),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("确认本次启动配置"),
            )
            .child(grid)
    }

    fn wizard_footer(
        &self,
        dialog: &super::NewDialog,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .h(px(60.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px(px(22.))
            .bg(theme.titlebar)
            .border_t_1()
            .border_color(theme.border)
            .child(self.button(
                "wizard-cancel",
                "取消",
                false,
                Action::CloseOverlay,
                theme,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(dialog.step > 0, |row| {
                        row.child(self.button(
                            "wizard-prev",
                            "上一步",
                            false,
                            Action::WizardPrev,
                            theme,
                            cx,
                        ))
                    })
                    .child(self.button(
                        "wizard-next",
                        if dialog.step >= 3 {
                            "启动实例"
                        } else {
                            "下一步"
                        },
                        true,
                        Action::WizardNext,
                        theme,
                        cx,
                    )),
            )
    }

    fn render_desktop_feedback(
        &self,
        feedback: &crate::desktop::feedback::DesktopFeedback,
        theme: &Theme,
    ) -> Div {
        use crate::desktop::feedback::{FeedbackPhase, StepState};
        let color = rgba((feedback.phase_color() << 8) | 0xff);
        let soft = rgba((feedback.phase_color() << 8) | 0x28);
        let phase_soft = match feedback.phase {
            FeedbackPhase::Running => rgba(0xf7ba8e28),
            FeedbackPhase::Completed => rgba(0x98dcb828),
            FeedbackPhase::Failed => rgba(0xff9e9028),
        };
        let description = feedback
            .error
            .clone()
            .unwrap_or_else(|| feedback.description.clone());
        let mut steps = div().flex().items_center().gap_1p5();
        for (index, step) in feedback.steps.iter().enumerate() {
            if index > 0 {
                steps = steps.child(div().text_size(px(12.)).text_color(theme.muted).child("›"));
            }
            let (foreground, background) = match step.state {
                StepState::Done => (theme.success, theme.success_soft),
                StepState::Active => (color, soft),
                StepState::Failed => (theme.danger, rgba(0xff9e9028)),
                StepState::Pending => (theme.muted, theme.muted_bg),
            };
            let marker = if step.state == StepState::Done {
                "✓".to_string()
            } else {
                (index + 1).to_string()
            };
            steps = steps.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .h(px(25.))
                    .px_2()
                    .rounded(px(7.))
                    .bg(background)
                    .border_1()
                    .border_color(if step.state == StepState::Active {
                        color
                    } else {
                        background
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .h(px(16.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(foreground)
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                            .child(marker),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(foreground)
                            .child(step.label.clone()),
                    ),
            );
        }
        div()
            .absolute()
            .top(px(58.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(640.))
                    .rounded(px(12.))
                    .bg(theme.card)
                    .border_2()
                    .border_color(color)
                    .px_3()
                    .py_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .w(px(25.))
                                            .h(px(25.))
                                            .rounded(px(7.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(rgb(crate::desktop::feedback::TERRACOTTA))
                                            .text_size(px(10.))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(0xffffff))
                                            .child("AI"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w(px(0.))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(format!(
                                                        "电脑控制 · {}",
                                                        feedback.title
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(
                                                        if feedback.phase == FeedbackPhase::Failed {
                                                            theme.danger
                                                        } else {
                                                            theme.secondary
                                                        },
                                                    )
                                                    .truncate()
                                                    .child(description),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .rounded_full()
                                    .bg(phase_soft)
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .child(feedback.phase_label()),
                            ),
                    )
                    .child(
                        div()
                            .mt_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(steps)
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(theme.muted)
                                    .child(feedback.context.clone()),
                            ),
                    ),
            )
    }

    fn render_toast(&self, message: String, theme: &Theme) -> Div {
        div()
            .absolute()
            .bottom(px(54.))
            .left(px(230.))
            .max_w(px(520.))
            .px_4()
            .py_2()
            .rounded_lg()
            .bg(theme.card)
            .border_1()
            .border_color(theme.accent)
            .text_size(px(11.5))
            .child(message)
    }

    fn panel(&self, theme: &Theme) -> Div {
        div()
            .flex()
            .flex_col()
            .p_4()
            .rounded_lg()
            .bg(theme.card)
            .border_1()
            .border_color(theme.border)
    }

    fn section(&self, title: &str, body: Div, theme: &Theme) -> Div {
        self.panel(theme)
            .child(
                div()
                    .mb_3()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title.to_string()),
            )
            .child(body)
    }

    fn section_badge(&self, title: &str, badge: &str, body: Div, theme: &Theme) -> Div {
        self.panel(theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_3()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(1.))
                            .rounded_full()
                            .bg(theme.muted_bg)
                            .text_size(px(9.5))
                            .text_color(theme.secondary)
                            .child(badge.to_string()),
                    ),
            )
            .child(body)
    }

    fn label(&self, text: &str, theme: &Theme) -> Div {
        div()
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme.secondary)
            .child(text.to_string())
    }

    fn count_pill(&self, text: String, color: gpui::Rgba, theme: &Theme) -> Div {
        div()
            .px_3()
            .py(px(4.))
            .rounded_full()
            .bg(alpha(color, if theme.dark { 0.16 } else { 0.10 }))
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(text)
    }

    fn pill(&self, text: String, color: gpui::Rgba, theme: &Theme) -> Div {
        div()
            .px_2()
            .py(px(1.))
            .rounded_full()
            .bg(alpha(color, if theme.dark { 0.18 } else { 0.12 }))
            .text_size(px(9.5))
            .text_color(color)
            .child(text)
    }

    fn empty_panel(&self, text: &str, theme: &Theme) -> Div {
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(96.))
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .text_size(px(11.5))
            .text_color(theme.muted)
            .child(text.to_string())
    }

    fn table_header(&self, columns: &[(&str, f32)], theme: &Theme) -> Div {
        let mut row = div()
            .flex()
            .items_center()
            .h(px(30.))
            .px_2()
            .rounded_md()
            .bg(theme.muted_bg)
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme.secondary);
        for (label, width) in columns {
            row = row.child(if *width == 0. {
                div().flex_1().min_w(px(0.)).child(label.to_string())
            } else {
                div().w(px(*width)).flex_shrink_0().child(label.to_string())
            });
        }
        row
    }

    fn text_field_box(
        &self,
        id: &str,
        value: &str,
        field: Field,
        height: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = self.focus == Some(field);
        let display = if value.is_empty() && !focused {
            div().text_size(px(11.5)).text_color(theme.muted).child(" ")
        } else {
            div()
                .text_size(px(11.5))
                .text_color(theme.text)
                .truncate()
                .child(format!("{}{}", value, if focused { "│" } else { "" }))
        };
        div()
            .id(SharedString::from(format!("field-{id}")))
            .relative()
            .mt_1()
            .h(px(height))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(theme.input)
            .border_1()
            .border_color(if focused { theme.accent } else { theme.border })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.focus = Some(field);
                    window.focus(&this.focus_handle);
                    cx.notify();
                }),
            )
            .child(display)
            .child(
                div()
                    .id(SharedString::from(format!("field-hit-{id}")))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.focus = Some(field);
                            window.focus(&this.focus_handle);
                            cx.notify();
                        }),
                    ),
            )
    }

    fn text_area(
        &self,
        id: &str,
        value: &str,
        field: Field,
        height: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = self.focus == Some(field);
        div()
            .id(SharedString::from(format!("area-{id}")))
            .mt_1()
            .h(px(height))
            .p_2()
            .rounded_md()
            .bg(theme.muted_bg)
            .border_1()
            .border_color(if focused { theme.accent } else { theme.border })
            .font_family(theme.mono())
            .text_size(px(10.5))
            .text_color(theme.text)
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.focus = Some(field);
                    window.focus(&this.focus_handle);
                    cx.notify();
                }),
            )
            .child(format!("{}{}", value, if focused { "│" } else { "" }))
    }

    fn button(
        &self,
        id: &str,
        label: impl Into<SharedString>,
        primary: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = label.into();
        let hover_bg = if primary {
            theme.accent_hover
        } else {
            theme.card_hover
        };
        let action_overlay = action.clone();
        div()
            .id(SharedString::from(format!("button-{id}")))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .h(px(36.))
            .px_4()
            .rounded_md()
            .cursor_pointer()
            .border_1()
            .border_color(if primary { theme.accent } else { theme.border })
            .bg(if primary { theme.accent } else { theme.input })
            .text_color(if primary { rgb(0xffffff) } else { theme.text })
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .hover(move |style| style.bg(hover_bg))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.on_action(action.clone(), window, cx)),
            )
            .child(label)
            .child(
                div()
                    .id(SharedString::from(format!("button-hit-{id}")))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.on_action(action_overlay.clone(), window, cx)
                        }),
                    ),
            )
    }

    fn compact_button(
        &self,
        id: &str,
        label: &str,
        primary: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("compact-{id}")))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .h(px(26.))
            .px_2()
            .rounded_md()
            .cursor_pointer()
            .border_1()
            .border_color(if primary { theme.accent } else { theme.border })
            .bg(if primary { theme.accent } else { theme.input })
            .text_color(if primary { rgb(0xffffff) } else { theme.text })
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .hover(move |style| {
                style.bg(if primary {
                    theme.accent_hover
                } else {
                    theme.card_hover
                })
            })
            .child(label.to_string())
            .child(self.action_overlay(format!("compact-hit-{id}"), action, cx))
    }

    fn small_action(
        &self,
        id: &str,
        label: &str,
        enabled: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let button = self.compact_button(id, label, false, action, theme, cx);
        if enabled {
            button
        } else {
            button.opacity(0.45).cursor_default()
        }
    }

    fn icon_button(
        &self,
        id: &'static str,
        _glyph: &'static str,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("icon-{id}")))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(px(22.))
            .h(px(22.))
            .rounded_md()
            .cursor_pointer()
            .text_color(theme.secondary)
            .hover(move |style| style.bg(theme.card_hover))
            .child(
                svg()
                    .path(self.icon_path("nav", id))
                    .w(px(14.))
                    .h(px(14.))
                    .text_color(theme.secondary),
            )
            .child(self.action_overlay(format!("icon-hit-{id}"), action, cx))
    }

    fn toggle_control(
        &self,
        on: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!(
                "toggle-{:?}-{on}",
                std::mem::discriminant(&action)
            )))
            .relative()
            .w(px(34.))
            .h(px(18.))
            .flex_shrink_0()
            .rounded_full()
            .bg(if on { theme.accent } else { theme.border })
            .p(px(2.))
            .flex()
            .cursor_pointer()
            .when(on, |row| row.justify_end())
            .child(div().w(px(14.)).h(px(14.)).rounded_full().bg(rgb(0xffffff)))
            .child(self.action_overlay(
                format!("toggle-hit-{:?}-{on}", std::mem::discriminant(&action)),
                action,
                cx,
            ))
    }

    fn action_overlay(
        &self,
        id: String,
        action: Action,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(id))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.on_action(action.clone(), window, cx)),
            )
    }

    fn choice(
        &self,
        id: &str,
        label: &str,
        selected: bool,
        action: Action,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("choice-{id}")))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .h(px(32.))
            .rounded_md()
            .cursor_pointer()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(if selected {
                theme.accent_soft
            } else {
                theme.input
            })
            .text_size(px(11.))
            .text_color(if selected {
                theme.accent
            } else {
                theme.secondary
            })
            .on_click(
                cx.listener(move |this, _, window, cx| this.on_action(action.clone(), window, cx)),
            )
            .child(label.to_string())
    }

    fn choice_row(
        &self,
        prefix: &str,
        labels: &[&str],
        selected: usize,
        input: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().gap_2();
        for (index, label) in labels.iter().enumerate() {
            let action = if input {
                Action::SelectInput(index)
            } else {
                Action::SelectScreen(index)
            };
            row = row.child(self.choice(
                &format!("{prefix}-{index}"),
                label,
                index == selected,
                action,
                theme,
                cx,
            ));
        }
        row
    }

    fn browser_mark(&self) -> Div {
        div()
            .w(px(20.))
            .h(px(20.))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(0x4285f4))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(11.))
                    .h(px(11.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(0xea4335))),
            )
    }

    fn browser_mark_large(&self) -> Div {
        div()
            .w(px(38.))
            .h(px(38.))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(0x4285f4))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(21.))
                    .h(px(21.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(11.)).h(px(11.)).rounded_full().bg(rgb(0xea4335))),
            )
    }

    fn badge(&self, instance: &BrowserInstance) -> Div {
        let tint = badge_color(&instance.dock_badge);
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(24.))
            .h(px(24.))
            .rounded(px(5.))
            .bg(tint)
            .text_color(rgb(0xffffff))
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::BOLD)
            .child(if instance.dock_badge.is_empty() {
                "·".to_string()
            } else {
                instance.dock_badge.clone()
            })
    }

    fn thumbnail(
        &self,
        instance: &BrowserInstance,
        width: f32,
        height: f32,
        theme: &Theme,
    ) -> gpui::AnyElement {
        let path = instance
            .thumbnail_path
            .as_ref()
            .filter(|path| path.exists())
            .cloned();
        if let Some(path) = path {
            if let Ok(bytes) = std::fs::read(&path) {
                return img(ImageSource::Image(Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    bytes,
                ))))
                .w(px(width))
                .h(px(height))
                .object_fit(ObjectFit::Cover)
                .into_any_element();
            }
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .text_size(px(10.5))
            .text_color(theme.muted)
            .child(div().text_size(px(18.)).child("▧"))
            .child("等待页面预览")
            .into_any_element()
    }

    fn running_count(&self) -> usize {
        self.snapshot
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .count()
    }

    fn running_instances(&self) -> Vec<&BrowserInstance> {
        self.snapshot
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .collect()
    }

    fn history_instances(&self) -> Vec<&BrowserInstance> {
        self.snapshot
            .instances
            .iter()
            .filter(|instance| instance.status != InstanceStatus::Running)
            .collect()
    }
}

fn cell(width: f32, child: impl IntoElement) -> Div {
    div().w(px(width)).flex_shrink_0().child(child)
}

fn text_muted(text: impl Into<String>, theme: &Theme) -> Div {
    div()
        .text_size(px(10.5))
        .text_color(theme.secondary)
        .truncate()
        .child(text.into())
}

fn duration_label(instance: &BrowserInstance) -> String {
    let seconds = Utc::now()
        .signed_duration_since(instance.started_at)
        .num_seconds()
        .max(0);
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    )
}

fn relative_time(instance: &BrowserInstance) -> String {
    let seconds = Utc::now()
        .signed_duration_since(instance.started_at)
        .num_seconds()
        .max(0);
    if seconds < 60 {
        "刚刚".into()
    } else if seconds < 3600 {
        format!("{} 分钟前", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} 小时前", seconds / 3600)
    } else {
        format!("{} 天前", seconds / 86_400)
    }
}

fn page_url(instance: &BrowserInstance) -> String {
    instance
        .last_page_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| instance.start_url.clone())
}

fn page_title(instance: &BrowserInstance) -> String {
    instance
        .last_page_title
        .clone()
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| page_url(instance))
}

fn network_label(instance: &BrowserInstance) -> (String, String) {
    if instance.settings.proxy_server.trim().is_empty() {
        ("无代理".into(), "直连".into())
    } else {
        (
            format!(
                "{} 代理",
                instance.settings.proxy_scheme.raw().to_uppercase()
            ),
            instance.settings.proxy_server.clone(),
        )
    }
}

fn proxy_badge(instance: &BrowserInstance) -> String {
    if instance.settings.proxy_server.trim().is_empty() {
        "无代理".into()
    } else {
        "HTTP 代理".into()
    }
}

fn proxy_detail(instance: &BrowserInstance) -> String {
    if instance.settings.proxy_server.trim().is_empty() {
        "无代理 · 直连".into()
    } else {
        instance.settings.proxy_server.clone()
    }
}

fn detail_row(label: &str, value: String, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .py(px(5.))
        .child(
            div()
                .w(px(86.))
                .flex_shrink_0()
                .text_size(px(10.5))
                .text_color(theme.secondary)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .truncate()
                .child(value),
        )
}

fn alpha(color: gpui::Rgba, value: f32) -> gpui::Rgba {
    gpui::Rgba { a: value, ..color }
}

fn badge_color(badge: &str) -> gpui::Rgba {
    let colors = [
        rgb(0xe2571b),
        rgb(0x2563eb),
        rgb(0x7c3aed),
        rgb(0x0d9488),
        rgb(0xdb2777),
        rgb(0xca8a04),
    ];
    let index = badge
        .bytes()
        .next()
        .map(|byte| (byte as usize) % colors.len())
        .unwrap_or(0);
    colors[index]
}

impl Render for Console {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_root(window, cx)
    }
}
