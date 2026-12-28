//! "System Information" and "System Report" of the Help menu: a window with a
//! text to read and to copy.

use super::settings_window as window;
use crate::app::SteamApp;
use crate::diagnostics;
use egui::{Color32, Context, FontId, Layout, Margin, Stroke, StrokeKind, Ui, UiBuilder, ViewportId, vec2};
use i18n::t;
use ui::{steam_style as s, widgets as w};

/// How long the button says that it has copied the text, in seconds.
const COPIED: f64 = 1.5;

/// Which text the window shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    System,
    /// The same with the last crash and the end of the log.
    Report,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::System => t!("System Information"),
            Page::Report => t!("System Report"),
        }
    }

    /// The first size of the window and the smallest one.
    fn size(self) -> ([f32; 2], [f32; 2]) {
        match self {
            Page::System => ([600.0, 500.0], [600.0, 300.0]),
            Page::Report => ([900.0, 800.0], [600.0, 300.0]),
        }
    }

    fn window(self) -> ViewportId {
        ViewportId::from_hash_of(("system-info-window", self as u8))
    }
}

/// The open window. It is kept in egui's memory, so that the settings can open it too.
#[derive(Clone)]
struct Open {
    page: Page,
    /// Read once: some of it comes from the disk.
    text: Option<std::sync::Arc<String>>,
    /// It was asked for again: it comes to the front.
    raise: bool,
}

fn open_id() -> egui::Id {
    egui::Id::unique("steam-system-info")
}

/// Opens the window, or brings it to the front with a new text. The other of
/// the two makes room for it.
pub fn open(ctx: &Context, page: Page) {
    let old = ctx.data(|d| d.get_temp::<Open>(open_id()));
    let raise = old.as_ref().is_some_and(|open| open.page == page && open.text.is_some());
    if let Some(old) = old.filter(|open| open.page != page) {
        window::closed(ctx, old.page.window());
    }
    ctx.data_mut(|d| d.insert_temp(open_id(), Open { page, text: None, raise }));
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Called on every frame, see [`super::windows`].
pub fn show(app: &SteamApp, ctx: &Context) {
    let Some(mut open) = ctx.data(|d| d.get_temp::<Open>(open_id())) else { return };
    let text = open.text.take().unwrap_or_else(|| {
        let screen = ctx.input(|i| i.viewport().monitor_size.map(|size| size * i.pixels_per_point()));
        let system = diagnostics::system_info(screen, &app.local.libraries);
        std::sync::Arc::new(if open.page == Page::Report { diagnostics::report(&system) } else { system })
    });
    open.text = Some(text.clone());
    let raise = std::mem::take(&mut open.raise);
    ctx.data_mut(|d| d.insert_temp(open_id(), open.clone()));
    let (id, title, (size, least)) = (open.page.window(), open.page.title(), open.page.size());
    if raise && window::raise(ctx, app.tray.wayland(), id, title) {
        return;
    }
    let mut close = false;
    let stays = window::window_from(ctx, id, title, size, least, |ui| close = contents(ui, open.page, &text));
    if close || !stays {
        ctx.data_mut(|d| d.remove::<Open>(open_id()));
        if close {
            window::closed(ctx, id);
        }
    }
}

/// True when it is to be closed.
fn contents(ui: &mut Ui, page: Page, text: &str) -> bool {
    let all = ui.max_rect();
    ui.painter().rect_filled(all, 0.0, s::hex(0x171d25));
    let inner = all.shrink(24.0);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inner));
    ui.spacing_mut().item_spacing.y = 0.0;
    s::page_title(&mut ui, page.title());
    ui.add_space(-16.0);
    let about = match page {
        Page::System => t!("Hardware and software of this computer:"),
        Page::Report => t!("Aurora has gathered the end of its log and the following data for your system. Nothing is sent. Names, addresses and tokens are taken out as far as Aurora can recognize them: read it before you pass it on."),
    };
    s::text(&mut ui, about, 14.0, 20.0, s::TEXT_DIM);
    ui.add_space(16.0);
    let height = (inner.bottom() - ui.cursor().top() - 16.0 - 32.0).max(60.0);
    let (field, _) = ui.allocate_exact_size(vec2(inner.width(), height), egui::Sense::hover());
    ui.painter().rect(field, 2.0, s::CARD, Stroke::new(1.0, s::hex(0x0e141b)), StrokeKind::Inside);
    w::gradient(ui.painter(), field.shrink(1.0).with_max_y(field.top() + 5.0), Color32::from_black_alpha(64), Color32::TRANSPARENT, false);
    let mut inside = ui.new_child(UiBuilder::new().max_rect(field.shrink(1.0)));
    match page {
        Page::System => sections(&mut inside, text),
        Page::Report => lines(&mut inside, text),
    }
    ui.add_space(16.0);
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let mut close = false;
    ui.with_layout(Layout::right_to_left(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        close = s::button_sized(ui, t!("Close"), s::Look::Grey, 32.0, 14.0, 124.0).clicked();
        if page == Page::Report && s::button_sized(ui, t!("Open the log folder"), s::Look::Grey, 32.0, 14.0, 124.0).clicked() {
            local::open_folder(&diagnostics::log_folder());
        }
        // The button itself answers for a moment that the text was copied.
        let (id, now) = (ui.scope_id().with("copied"), ui.input(|i| i.time));
        let left = ui.data(|d| d.get_temp::<f64>(id)).map_or(0.0, |since| since + COPIED - now);
        if left > 0.0 {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        if s::button_sized(ui, if left > 0.0 { t!("Copied!") } else { t!("Copy") }, s::Look::Blue, 32.0, 14.0, 124.0).clicked() {
            ui.ctx().copy_text(text.to_owned());
            ui.data_mut(|d| d.insert_temp(id, now));
        }
    });
    close || escape
}

/// The titles of the text larger than what stands under them.
fn sections(ui: &mut Ui, text: &str) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        egui::Frame::new().inner_margin(Margin::symmetric(20, 0)).show(ui, |ui| {
            for line in text.lines().filter(|line| !line.is_empty()) {
                let (line, font, color) = match line.strip_prefix("    ") {
                    Some(line) => (line, w::font(14.0), s::hex(0xb8bcbf)),
                    None => (line, w::font_bold(18.0), s::TEXT),
                };
                let title = font.size > 14.0;
                ui.add_space(if title { 18.0 } else { 0.0 });
                written(ui, line, font, 22.0, color, egui::TextWrapMode::Wrap);
                ui.add_space(if title { 5.0 } else { 0.0 });
            }
            ui.add_space(18.0);
        });
    });
}

/// The text as it is copied.
fn lines(ui: &mut Ui, text: &str) {
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        egui::Frame::new().inner_margin(Margin::same(15)).show(ui, |ui| written(ui, text, FontId::monospace(13.0), 20.0, s::TEXT, egui::TextWrapMode::Extend));
    });
}

/// Text that can be selected.
fn written(ui: &mut Ui, text: &str, font: FontId, height: f32, color: Color32, wrap: egui::TextWrapMode) {
    let format = egui::TextFormat { line_height: Some(height), valign: egui::Align::Center, ..egui::TextFormat::simple(font, color) };
    let job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    ui.add(egui::Label::new(job).wrap_mode(wrap).selectable(true));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(page: Page) -> (Vec<String>, Vec<(egui::Rect, Color32)>) {
        window::painted(|ui| assert!(!contents(ui, page, "Memory:\n    RAM: 32 GB\n\nStorage:\n    Folder 1")))
    }

    #[test]
    fn a_click_on_copy_is_answered() {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        let frame = |time: f64, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 500.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, time: Some(time), events, ..Default::default() }, |ui| _ = contents(ui, Page::System, "Memory:"));
            out.textures_delta.clear();
            let copied = out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == "Memory:"));
            (window::texts(&out.shapes), copied)
        };
        let find = |shown: &[(String, egui::Rect)], text: &str| shown.iter().find(|t| t.0 == text).map(|t| t.1.center());
        let pos = find(&frame(0.0, vec![]).0, "Copy").unwrap();
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(0.1, vec![egui::Event::PointerMoved(pos), button(true)]);
        assert!(frame(0.2, vec![button(false)]).1);
        assert!(find(&frame(0.3, vec![]).0, "Copied!").is_some());
        assert!(find(&frame(0.2 + COPIED, vec![]).0, "Copy").is_some());
    }

    #[test]
    fn the_system_is_shown_in_sections_and_the_report_as_it_is_copied() {
        let (system, rects) = shown(Page::System);
        for text in ["System Information", "Memory:", "RAM: 32 GB", "Storage:", "Folder 1", "Copy", "Close"] {
            assert!(system.iter().any(|t| t == text), "{text} is missing in {system:?}");
        }
        assert!(!system.iter().any(|t| t == "Open the log folder"));
        // The field begins under one line of text and ends 16 over the buttons.
        let field = rects.iter().find(|r| r.1 == s::CARD).unwrap().0;
        assert_eq!((field.left(), field.top()), (24.0, 24.0 + 28.0 + 4.0 + 20.0 + 16.0));
        let (report, _) = shown(Page::Report);
        assert!(report.iter().any(|t| t.contains("    RAM: 32 GB\n")), "{report:?}");
        assert!(report.iter().any(|t| t == "Open the log folder") && report.iter().any(|t| t.contains("read it before")), "{report:?}");
    }
}
