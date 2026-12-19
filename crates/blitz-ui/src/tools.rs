//! Command-line tools from plugins. Switched-on tools are verified or downloaded in the
//! background, and new tabs get every one that is in place on their `PATH`.
use crate::{Blitz, Text};
use blitz_core::Launch;
use gpui::Context;

impl Blitz {
    /// Verifies or downloads each switched-on tool not yet checked in this window. A tab opened
    /// before its download finishes starts without that tool. A failure is reported in
    /// Settings → Plugins, and the next new tab tries again.
    pub(crate) fn prepare_tools(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<_> = self
            .shells
            .tools
            .iter()
            .filter(|tool| {
                self.config.prefs.plugin_enabled(&tool.plugin)
                    && !self.tools_checked.contains(&tool.id)
            })
            .cloned()
            .collect();
        for tool in pending {
            self.tools_checked.insert(tool.id.clone());
            self.tool_downloads.push(tool.name.clone());
            cx.spawn(async move |view, cx| {
                let (id, name) = (tool.id.clone(), tool.name.clone());
                let result = cx
                    .background_executor()
                    .spawn(async move { tool.prepare() })
                    .await;
                let _ = view.update(cx, |app, cx| {
                    if let Some(i) = app.tool_downloads.iter().position(|n| *n == name) {
                        app.tool_downloads.remove(i);
                    }
                    if let Err(err) = result {
                        let error = err.to_string();
                        let message = app
                            .format(Text::ToolSetupFailed, &[("name", &name), ("error", &error)]);
                        app.settings.plugin_status = Some((true, message));
                        app.tools_checked.remove(&id);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Puts every switched-on tool that is in place first on the launch's `PATH`.
    pub(crate) fn apply_tools(&self, launch: &mut Launch) {
        for tool in &self.shells.tools {
            if self.config.prefs.plugin_enabled(&tool.plugin) && tool.installed() {
                tool.apply(launch);
            }
        }
    }
}
