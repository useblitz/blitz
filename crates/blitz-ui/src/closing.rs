//! Check once per close gesture, including grouped closes and native window requests.
use blitz_core::TabId;
use gpui::{Context, PromptButton, PromptLevel, Window};

use crate::{Blitz, TabSearch, i18n::Text};

impl Blitz {
    pub(super) fn request_close(
        &mut self,
        ids: Vec<TabId>,
        window: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.checking_close {
            return;
        }
        let shells: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                let tab = self.live.get(id)?;
                (tab.session.is_some() && !tab.frame.ended).then_some(
                    if tab.frame.command_running {
                        None
                    } else {
                        tab.frame.shell_pid
                    },
                )
            })
            .collect();
        if shells.is_empty() || !self.config.settings.terminal.confirm_close {
            self.finish_close(ids, window, w, cx);
            return;
        }
        self.checking_close = true;
        let check = cx.background_executor().spawn(async move {
            shells.contains(&None)
                || has_jobs(&shells.into_iter().flatten().collect::<Vec<_>>()).unwrap_or(true)
        });
        cx.spawn_in(w, async move |view, cx| {
            let approved = if check.await {
                let Ok(answer) = view.update_in(cx, |app, w, cx| {
                    w.prompt(
                        PromptLevel::Warning,
                        &app.tr(Text::CloseRunning),
                        Some(&app.tr(Text::CloseWarning)),
                        &[
                            PromptButton::Cancel(app.tr(Text::KeepOpen)),
                            PromptButton::Other(app.tr(Text::CloseAnyway)),
                        ],
                        cx,
                    )
                }) else {
                    return;
                };
                answer.await == Ok(1)
            } else {
                true
            };
            let _ = view.update_in(cx, |app, w, cx| {
                app.checking_close = false;
                if approved && (!window || app.strip.order() == ids) {
                    app.finish_close(ids, window, w, cx);
                    if !window && !app.strip.order().is_empty() {
                        app.persist();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn finish_close(
        &mut self,
        ids: Vec<TabId>,
        window: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window {
            self.end_sessions();
            w.remove_window();
        } else if ids.len() == 1
            && self.config.settings.ui.new_tab_on_last_close
            && self.strip.order() == ids
        {
            self.tab_search = TabSearch::Closed;
            self.new_terminal_tab(w, cx);
            self.close(ids[0], w);
        } else {
            self.close_tabs(ids, w);
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn has_jobs(shells: &[u32]) -> Option<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::*,
    };
    // SAFETY: the snapshot is owned here, the entry has the required size, and the handle
    // stays valid until enumeration ends. No process memory or command lines are read.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as u32;
        let mut valid = Process32FirstW(handle, &mut entry);
        let mut result = None;
        while valid != 0 {
            let child = shells.contains(&entry.th32ParentProcessID);
            result = Some(child);
            if child {
                break;
            }
            valid = Process32NextW(handle, &mut entry);
        }
        CloseHandle(handle);
        result
    }
}

#[cfg(unix)]
fn has_jobs(shells: &[u32]) -> Option<bool> {
    let output = std::process::Command::new("/bin/ps")
        .args(["-A", "-o", "ppid="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        std::str::from_utf8(&output.stdout)
            .ok()?
            .split_whitespace()
            .filter_map(|s| s.parse::<u32>().ok())
            .any(|pid| shells.contains(&pid)),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn detects_a_child_of_the_requested_process() {
        #[cfg(windows)]
        let mut command = std::process::Command::new("cmd.exe");
        #[cfg(windows)]
        command.args(["/d", "/c", "pause"]);
        #[cfg(unix)]
        let mut command = std::process::Command::new("cat");
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("child");
        let found = super::has_jobs(&[std::process::id()]);
        let absent = super::has_jobs(&[u32::MAX]);
        let _ = child.kill();
        child.wait().expect("reap");
        assert_eq!(found, Some(true));
        assert_eq!(absent, Some(false));
    }
}
