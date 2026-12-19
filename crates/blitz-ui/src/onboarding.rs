//! Keep the first session behind the selected shell, fonts and optional local model.
use crate::{
    Blitz, SETTINGS, ai,
    builtin::{Builtin, Phase},
};
use blitz_settings::AiMode;
use gpui::{Context, Window};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(100);

impl Blitz {
    pub(crate) fn gated(&self) -> bool {
        self.settings.preparing
            || (self.config.first_run && (!self.restored || self.settings.setup.is_some()))
    }

    pub(crate) fn prepare_setup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.preparing {
            return;
        }
        self.settings.preparing = true;
        self.settings.preparation_error = None;
        cx.spawn_in(w, async move |view, cx| {
            // Finish can commit the very last edit. Wait for the serialized settings writer.
            loop {
                match view.update_in(cx, |app, _, _| {
                    app.settings.writing() || app.ai.key == ai::KeyState::Checking
                }) {
                    Ok(false) => break,
                    Ok(true) => cx.background_executor().timer(POLL).await,
                    Err(_) => return,
                }
            }
            let Ok(Some((managed, model))) = view.update_in(cx, |app, _, cx| {
                if app.settings.error.is_some() || app.config.error.is_some() {
                    app.settings.preparing = false;
                    cx.notify();
                    return None;
                }
                app.fonts.retry();
                app.fetch_fonts(cx);
                let model = app.ai_mode() == AiMode::Builtin;
                if model {
                    cx.global::<Builtin>().start();
                }
                let managed = app
                    .shell
                    .and_then(|i| app.shells.shells.get(i))
                    .and_then(|shell| Some((shell.managed.clone()?, shell.name.clone())));
                if let Some((_, name)) = &managed {
                    app.installing.push((SETTINGS, name.clone()));
                }
                cx.notify();
                Some((managed, model))
            }) else {
                return;
            };
            let shell = cx
                .background_executor()
                .spawn(async move {
                    if let Some((program, name)) = managed {
                        program.prepare().map_err(|err| format!("{name}: {err}"))?;
                    }
                    Ok::<_, String>(())
                })
                .await;
            loop {
                let done = view.update_in(cx, |app, w, cx| {
                    app.installing.retain(|(id, _)| *id != SETTINGS);
                    cx.notify();
                    let phase = if model {
                        cx.global::<Builtin>().phase()
                    } else {
                        Phase::Ready
                    };
                    let Some(result) = readiness(
                        &phase,
                        app.fonts.is_downloading(),
                        shell.as_ref().err(),
                        || {
                            app.fonts
                                .problems(&app.config.settings)
                                .first()
                                .map(|n| app.notice(n))
                        },
                        || app.tr(crate::Text::AiNoModel).to_string(),
                    ) else {
                        return false;
                    };
                    app.settings.preparing = false;
                    if let Err(message) = result {
                        app.settings.preparation_error = Some(message);
                        app.settings.scroll.set_offset(Default::default());
                        return true;
                    }
                    if app.config.first_run {
                        app.config.first_run = false;
                        if let Some(path) = &app.config.settings_path {
                            let marker = path.with_file_name("onboarding.pending");
                            cx.background_executor()
                                .spawn(async move {
                                    if let Err(err) = std::fs::remove_file(marker) {
                                        eprintln!("blitz: could not finish onboarding: {err}");
                                    }
                                })
                                .detach();
                        }
                    }
                    if app.strip.order() == [SETTINGS] {
                        let id = app.open_prepared(None, app.launch(), app.grid, None, w, cx);
                        app.select(id);
                    }
                    app.close(SETTINGS, w);
                    app.persist();
                    true
                });
                if !matches!(done, Ok(false)) {
                    return;
                }
                cx.background_executor().timer(POLL).await;
            }
        })
        .detach();
    }
}

fn readiness(
    phase: &Phase,
    fonts_pending: bool,
    shell_error: Option<&String>,
    font_error: impl FnOnce() -> Option<String>,
    unavailable: impl FnOnce() -> String,
) -> Option<Result<(), String>> {
    if fonts_pending || matches!(phase, Phase::Downloading { .. } | Phase::Starting) {
        return None;
    }
    if let Some(message) = shell_error.cloned().or_else(font_error) {
        return Some(Err(message));
    }
    Some(match phase {
        Phase::Ready => Ok(()),
        Phase::Failed(message) => Err(message.clone()),
        _ => Err(unavailable()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_ready_model_and_successful_downloads_allow_launch() {
        let check = |phase: Phase, pending, shell: Option<String>, font: Option<String>| {
            readiness(
                &phase,
                pending,
                shell.as_ref(),
                || font,
                || "unavailable".into(),
            )
        };
        for phase in [Phase::Starting, Phase::Downloading { done: 1, total: 2 }] {
            assert_eq!(check(phase, false, None, None), None);
        }
        assert_eq!(check(Phase::Ready, true, None, None), None);
        assert_eq!(check(Phase::Ready, false, None, None), Some(Ok(())));
        for result in [
            check(Phase::Ready, false, Some("shell".into()), None),
            check(Phase::Ready, false, None, Some("font".into())),
            check(Phase::Failed("model".into()), false, None, None),
            check(Phase::Idle, false, None, None),
        ] {
            assert!(matches!(result, Some(Err(_))));
        }
    }
}
