//! The plugins page of the settings. A child module of `builtin::plugins`.

use super::*;
use ui::steam_style as s;

impl Plugins {
    pub(super) fn steam_settings(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        s::note(ui, t!("Scripts you install yourself. Each one runs in a sandbox and only gets the permissions you approve."));
        let mut switched = None;
        for p in &self.list {
            let m = &p.manifest;
            let mut on = self.enabled.get(&m.id).is_some_and(|ap| permissions_approved(&m.permissions, ap));
            let allowed = if m.permissions.is_empty() {
                t!("No permissions").to_string()
            } else {
                t!("Permissions: {list}", list = m.permissions.iter().map(|p| permission(*p)).collect::<Vec<_>>().join(", "))
            };
            let mut help = vec![m.description.clone(), allowed];
            help.extend(p.error.as_ref().map(|e| format!("{}  {e}", icons::WARNING)));
            let value = if m.author.is_empty() { format!("v{}", m.version) } else { format!("v{}  {}", m.version, t!("by {author}", author = m.author)) };
            if s::setting_row(ui, &m.name, &value, &help.join("\n"), |ui| s::switch(ui, &mut on).changed()) {
                switched = Some((m.id.clone(), on));
            }
            let logs = p.logs();
            if logs.is_empty() {
                continue;
            }
            let open = self.show_logs.as_deref() == Some(&m.id);
            let lines = if open { logs.iter().rev().take(30).cloned().collect::<Vec<_>>().join("\n") } else { String::new() };
            if s::setting(ui, t!("Log"), &lines, |ui| s::card_button(ui, if open { t!("Hide log") } else { t!("Show log") }).clicked()) {
                self.show_logs = (!open).then(|| m.id.clone());
            }
        }
        for (path, e) in &self.broken {
            let name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            s::setting(ui, &name, &t!("Can't load: {error}", error = e), |_| {});
        }
        if self.list.is_empty() && self.broken.is_empty() {
            s::setting(ui, t!("No plugins installed"), t!("Drop a plugin folder into the plugins folder and press Reload."), |_| {});
        }
        s::group_title(ui, t!("Plugin files"));
        let (mut open, mut reload) = (false, false);
        s::setting(ui, t!("Plugins folder"), &self.dir.display().to_string(), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            open = s::card_button(ui, t!("Open")).clicked();
            reload = s::card_button(ui, t!("Reload")).clicked();
        });
        if open {
            local::open_folder(&self.dir);
        }
        if reload {
            self.loaded = false;
            self.ensure_loaded();
            ctx.toast(t!("Plugins reloaded"));
        }
        match switched {
            // The question about its permissions comes first.
            Some((id, true)) => self.consent = Some(id),
            Some((id, false)) => {
                self.enabled.remove(&id);
                if let Some(p) = self.list.iter_mut().find(|p| p.manifest.id == id) {
                    p.stop();
                }
            }
            None => {}
        }
        self.consent_dialog(ui, t);
    }
}

/// The name of a permission, with a warning when it acts for the player.
fn permission(p: Permission) -> String {
    if p.sensitive() { format!("{} {}", icons::WARNING, p.key()) } else { p.key().to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_says_when_there_is_no_plugin_and_where_they_go() {
        let mut plugins = Plugins::new();
        // As if the folder had been read, which would put the examples into it.
        plugins.loaded = true;
        plugins.dir = "/nowhere/plugins".into();
        use crate::steam::settings_window::{painted, with_ctx};
        let (texts, _) = painted(|ui| with_ctx(|ctx| plugins.steam_settings(ui, &Theme::default(), ctx)));
        assert!(texts.iter().any(|t| t == "No plugins installed"));
        assert!(texts.iter().any(|t| t == "/nowhere/plugins"));
        assert!(plugins.consent.is_none());
        assert_eq!(permission(Permission::LibraryRead), "library.read");
        assert!(permission(Permission::ChatWrite).starts_with(icons::WARNING));
    }
}
