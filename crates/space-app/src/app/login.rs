//! Login state belongs to macOS, never to imported preferences.
use crate::i18n::t;
use crate::widgets::{caption, secondary};
use eframe::egui;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Off,
    On,
    Approval,
    NotFound,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Enable,
    Disable,
    Review,
}

fn service() -> Option<objc2::rc::Retained<SMAppService>> {
    if !objc2::available!(macos = 13.0) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    if !contents.ends_with("Contents")
        || !contents.join("Info.plist").is_file()
        || contents.parent()?.extension()? != "app"
    {
        return None;
    }
    // SAFETY: guarded by OS availability and an application bundle.
    Some(unsafe { SMAppService::mainAppService() })
}
fn query() -> State {
    let Some(service) = service() else {
        return State::Unavailable;
    };
    // SAFETY: service is a retained main-app instance on macOS 13+.
    match unsafe { service.status() } {
        SMAppServiceStatus::NotRegistered => State::Off,
        SMAppServiceStatus::Enabled => State::On,
        SMAppServiceStatus::RequiresApproval => State::Approval,
        SMAppServiceStatus::NotFound => State::NotFound,
        _ => State::Unavailable,
    }
}

fn perform(action: Action) -> Result<(), String> {
    let service =
        service().ok_or_else(|| t("Open the signed app to manage login items.").to_owned())?;
    // SAFETY: only a click in the main-thread settings UI can reach this
    // branch. The bindings check the NSError result of both mutations.
    unsafe {
        match action {
            Action::Enable => service.registerAndReturnError(),
            Action::Disable => service.unregisterAndReturnError(),
            Action::Review => {
                SMAppService::openSystemSettingsLoginItems();
                Ok(())
            }
        }
        .map_err(|e| e.localizedDescription().to_string())
    }
}

fn controls(ui: &mut egui::Ui, state: State) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(t("Open at login")).strong());
        match state {
            State::Unavailable => {
                ui.label(caption("Open the signed app to manage login items."));
            }
            State::NotFound => {
                ui.label(caption(
                    "macOS could not find this service. Add the app in Login Items.",
                ));
                if ui.add(secondary("Review in System Settings")).clicked() {
                    action = Some(Action::Review);
                }
            }
            State::Off => {
                if ui.add(secondary("Enable")).clicked() {
                    action = Some(Action::Enable);
                }
            }
            State::On | State::Approval => {
                if state == State::Approval {
                    ui.label(caption("Approval required"));
                    if ui.add(secondary("Review in System Settings")).clicked() {
                        action = Some(Action::Review);
                    }
                } else {
                    ui.label(caption("Enabled"));
                }
                if ui.add(secondary("Disable")).clicked() {
                    action = Some(Action::Disable);
                }
            }
        }
    });
    action
}

pub(super) fn settings(ui: &mut egui::Ui) -> Result<(), String> {
    let id = egui::Id::new("login-status");
    let interval = Duration::from_secs(2);
    let cached = ui.ctx().data(|data| data.get_temp::<(Instant, State)>(id));
    let state = match cached {
        Some((at, state)) if at.elapsed() < interval => state,
        _ => {
            let state = query();
            ui.ctx()
                .data_mut(|d| d.insert_temp(id, (Instant::now(), state)));
            state
        }
    };
    ui.ctx().request_repaint_after(interval);
    if let Some(action) = controls(ui, state) {
        ui.ctx().data_mut(|d| d.remove::<(Instant, State)>(id));
        let outcome = perform(action);
        ui.ctx().request_repaint();
        return outcome;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn login_settings_only_request_an_action_after_a_click() {
        let _guard = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for (state, label, expected) in [
            (State::NotFound, "Review in System Settings", Action::Review),
            (State::Off, "Enable", Action::Enable),
            (State::On, "Disable", Action::Disable),
            (State::Approval, "Review in System Settings", Action::Review),
            (State::Approval, "Disable", Action::Disable),
        ] {
            let ctx = egui::Context::default();
            let draw = |events| {
                let mut result = None;
                let out = ctx.run(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| result = controls(ui, state));
                    },
                );
                (result, out)
            };
            let (none, out) = draw(vec![]);
            assert!(none.is_none());
            let pos = out
                .shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Text(txt) if txt.galley.text() == t(label) => {
                        Some(txt.pos + txt.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let (clicked, _) = draw(vec![
                egui::Event::PointerMoved(pos),
                event(true),
                event(false),
            ]);
            assert_eq!(clicked, Some(expected));
        }
    }

    #[test]
    #[ignore = "read-only check requires a signed app bundle on macOS 13+"]
    fn packaged_login_status_is_readable() {
        assert!(service().is_some());
        let status = query();
        eprintln!("packaged login item state {status:?}");
        assert_ne!(status, State::Unavailable);
        // A packaged ad-hoc build can return NotFound. It must never claim
        // that registration is enabled or offer the wrong mutation in that case.
        // SAFETY: service() checked OS and bundle availability above.
        let native = unsafe { service().unwrap().status() };
        assert_eq!(
            native,
            match status {
                State::On => SMAppServiceStatus::Enabled,
                State::Off => SMAppServiceStatus::NotRegistered,
                State::Approval => SMAppServiceStatus::RequiresApproval,
                State::NotFound => SMAppServiceStatus::NotFound,
                State::Unavailable => unreachable!(),
            }
        );
    }
}
