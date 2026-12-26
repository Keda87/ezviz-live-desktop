//! Login modal (email/password, then an MFA code step) and the message modal.
#![forbid(unsafe_code)]

use egui::{Id, Key, Modal, TextEdit, Ui};

use super::theme;
use crate::state::{Intent, Notice, Secret, Session};

pub const TITLE: &str = "Masuk ke EZVIZ";
pub const SUBTITLE: &str = "Gunakan akun EZVIZ. Kode MFA diminta jika diaktifkan.";
pub const SUBMIT: &str = "Masuk";
pub const SUBMIT_MFA: &str = "Kirim";
pub const CANCEL: &str = "Batal";
pub const OK: &str = "OK";
pub const EMAIL_LABEL: &str = "Email";
pub const PASSWORD_LABEL: &str = "Password";
pub const EMAIL_HINT: &str = "nama@email.com";
pub const MFA_LABEL: &str = "Kode MFA";
const FIELD_MARGIN: egui::Margin = egui::Margin::symmetric(10, 8);

/// Text typed into the dialog; lives in the app, not in the reducer.
#[derive(Default)]
pub struct LoginForm {
    pub email: String,
    pub password: String,
    pub code: String,
}

// Manual: a derive would print the password and the MFA code.
impl std::fmt::Debug for LoginForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginForm")
            .field("email", &self.email)
            .field("password", &"<redacted>")
            .field("code", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// Fields editable.
    Credentials,
    /// Waiting for the backend; fields disabled.
    Busy,
    Mfa {
        prompt: &'a str,
    },
}

pub fn step_of(session: &Session) -> Step<'_> {
    match session {
        Session::LoggingIn => Step::Busy,
        Session::MfaPending { prompt } => Step::Mfa { prompt },
        Session::LoggedOut | Session::Ready => Step::Credentials,
    }
}

fn buttons(ui: &mut Ui, submit_text: &str, can_submit: bool) -> (bool, bool) {
    let (mut submit, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.scope(|ui| {
                let width = 96.0;
                ui.set_width(width);
                submit = theme::primary_button(ui, can_submit, submit_text).clicked();
            });
            ui.scope(|ui| {
                ui.set_width(96.0);
                cancel = theme::secondary_button(ui, CANCEL).clicked();
            });
        });
    });
    (submit, cancel)
}

fn field_label(ui: &mut Ui, text: &str) {
    ui.label(theme::subtitle(text));
}

/// Draws the login modal and returns this frame's intents. The password and
/// the code are moved out of the form into a [`Secret`] on submit, so the
/// form is empty afterwards.
pub fn show(ctx: &egui::Context, form: &mut LoginForm, step: Step<'_>) -> Vec<Intent> {
    let mut intents = Vec::new();
    let modal = Modal::new(Id::unique("login_modal"))
        .frame(theme::dialog_frame(&ctx.global_style()))
        .show(ctx, |ui| {
            ui.set_width(360.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(theme::dialog_title(TITLE));
            match step {
                Step::Credentials | Step::Busy => {
                    ui.label(theme::subtitle(SUBTITLE));
                    let busy = step == Step::Busy;
                    let mut enter = false;
                    ui.add_enabled_ui(!busy, |ui| {
                        field_label(ui, EMAIL_LABEL);
                        ui.add(
                            TextEdit::singleline(&mut form.email)
                                .hint_text(EMAIL_HINT)
                                .margin(FIELD_MARGIN)
                                .desired_width(f32::INFINITY),
                        );
                        field_label(ui, PASSWORD_LABEL);
                        let password = ui.add(
                            TextEdit::singleline(&mut form.password)
                                .password(true)
                                .hint_text(PASSWORD_LABEL)
                                .margin(FIELD_MARGIN)
                                .desired_width(f32::INFINITY),
                        );
                        enter = password.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    });
                    let (clicked, cancel) = buttons(ui, SUBMIT, !busy);
                    if (clicked || enter) && !busy {
                        intents.push(Intent::SubmitLogin {
                            email: form.email.clone(),
                            password: Secret::new(std::mem::take(&mut form.password)),
                        });
                    }
                    if cancel {
                        form.password.clear();
                        intents.push(Intent::CloseLogin);
                    }
                }
                Step::Mfa { prompt } => {
                    ui.label(prompt);
                    field_label(ui, MFA_LABEL);
                    let code = ui.add(
                        TextEdit::singleline(&mut form.code)
                            .hint_text(MFA_LABEL)
                            .margin(FIELD_MARGIN)
                            .desired_width(f32::INFINITY),
                    );
                    let enter = code.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let (clicked, cancel) = buttons(ui, SUBMIT_MFA, true);
                    if clicked || enter {
                        intents.push(Intent::SubmitMfa {
                            code: Secret::new(std::mem::take(&mut form.code)),
                        });
                    }
                    if cancel {
                        form.code.clear();
                        intents.push(Intent::CancelMfa);
                    }
                }
            }
        });
    if modal.should_close() && intents.is_empty() {
        form.code.clear();
        form.password.clear();
        intents.push(match step {
            Step::Mfa { .. } => Intent::CancelMfa,
            _ => Intent::CloseLogin,
        });
    }
    intents
}

/// Draws a message modal; returns `DismissNotice` when it is closed.
pub fn show_notice(ctx: &egui::Context, notice: &Notice) -> Option<Intent> {
    let mut dismissed = false;
    let modal = Modal::new(Id::unique("notice_modal"))
        .frame(theme::dialog_frame(&ctx.global_style()))
        .show(ctx, |ui| {
            ui.set_width(320.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(theme::dialog_title(&notice.title));
            ui.label(&notice.text);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.set_width(96.0);
                    dismissed = theme::primary_button(ui, true, OK).clicked();
                });
            });
        });
    (dismissed || modal.should_close()).then_some(Intent::DismissNotice)
}
