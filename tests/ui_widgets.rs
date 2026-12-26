//! Widget-level UI tests: each building block runs alone in a kittest harness.

use egui::{Event, Modifiers, PointerButton, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use ezviz_live::state::{AppState, Channel, Intent, PtzDirection, Secret, Session, Stream};
use ezviz_live::ui::login::{self, LoginForm, Step};
use ezviz_live::ui::overlay::Overlay;
use ezviz_live::ui::ptz::PtzPad;
use ezviz_live::ui::sidebar::{self, SidebarView};
use ezviz_live::ui::{theme, video};

fn press(harness: &Harness<'_, impl Sized>, pos: Pos2, pressed: bool) {
    harness.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

// ------------------------------------------------------------------- PTZ

struct PadProbe {
    pad: PtzPad,
    enabled: bool,
    intents: Vec<Intent>,
}

fn pad_harness(enabled: bool) -> Harness<'static, PadProbe> {
    let probe = PadProbe {
        pad: PtzPad::default(),
        enabled,
        intents: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(vec2(320.0, 200.0))
        .build_ui_state(
            |ui, probe: &mut PadProbe| {
                theme::apply(ui.ctx());
                let intents = probe.pad.show(ui, probe.enabled);
                probe.intents.extend(intents);
            },
            probe,
        );
    harness.run();
    harness
}

#[test]
fn ptz_press_move_outside_release_yields_start_then_stop() {
    let mut harness = pad_harness(true);
    let rect = harness.get_by_label("PTZ atas").rect();
    let inside = rect.center();
    let outside = Pos2::new(310.0, 190.0);
    assert!(!rect.contains(outside));

    harness.event(Event::PointerMoved(inside));
    harness.step();
    press(&harness, inside, true);
    harness.step();
    assert_eq!(
        harness.state().intents,
        vec![Intent::PtzPress(PtzDirection::Up)]
    );

    // The pointer leaves the button while still pressed: still held, no STOP.
    harness.event(Event::PointerMoved(outside));
    harness.step();
    harness.step();
    assert_eq!(
        harness.state().intents.len(),
        1,
        "no event while the button stays held"
    );
    assert_eq!(harness.state().pad.held(), Some(PtzDirection::Up));

    press(&harness, outside, false);
    harness.step();
    assert_eq!(
        harness.state().intents,
        vec![Intent::PtzPress(PtzDirection::Up), Intent::PtzRelease]
    );
    assert_eq!(harness.state().pad.held(), None);
}

#[test]
fn ptz_release_inside_the_button_also_stops() {
    let mut harness = pad_harness(true);
    let center = harness.get_by_label("PTZ bawah kanan").rect().center();
    harness.event(Event::PointerMoved(center));
    harness.step();
    press(&harness, center, true);
    harness.step();
    press(&harness, center, false);
    harness.step();
    assert_eq!(
        harness.state().intents,
        vec![
            Intent::PtzPress(PtzDirection::DownRight),
            Intent::PtzRelease
        ]
    );
}

#[test]
fn a_disabled_pad_never_presses_and_disabling_releases() {
    let mut harness = pad_harness(false);
    let center = harness.get_by_label("PTZ kiri").rect().center();
    harness.event(Event::PointerMoved(center));
    harness.step();
    press(&harness, center, true);
    harness.step();
    press(&harness, center, false);
    harness.step();
    assert!(harness.state().intents.is_empty());

    // Enabled, press and hold; then the pad is disabled (selection lost).
    harness.state_mut().enabled = true;
    harness.step();
    harness.event(Event::PointerMoved(center));
    harness.step();
    press(&harness, center, true);
    harness.step();
    harness.state_mut().enabled = false;
    harness.step();
    harness.step();
    assert_eq!(
        harness.state().intents,
        vec![Intent::PtzPress(PtzDirection::Left), Intent::PtzRelease]
    );
}

// --------------------------------------------------------------- sidebar

struct SidebarProbe {
    channels: Vec<Channel>,
    selected: Option<usize>,
    intents: Vec<Intent>,
}

fn camera(name: &str, serial: &str, online: bool, encrypted: bool) -> Channel {
    Channel {
        serial: serial.into(),
        channel: 1,
        label: format!("{name}  ({serial} ch1)"),
        online,
        encrypted,
    }
}

fn sidebar_harness(probe: SidebarProbe) -> Harness<'static, SidebarProbe> {
    sidebar_harness_with_dt(probe, 0.25)
}

fn sidebar_harness_with_dt(probe: SidebarProbe, step_dt: f32) -> Harness<'static, SidebarProbe> {
    let mut harness = Harness::builder()
        .with_size(vec2(220.0, 800.0))
        .with_step_dt(step_dt)
        .build_ui_state(
            |ui, p: &mut SidebarProbe| {
                theme::apply(ui.ctx());
                let view = SidebarView {
                    channels: &p.channels,
                    selected: p.selected,
                };
                let intents = sidebar::show(ui, &view);
                p.intents.extend(intents);
            },
            probe,
        );
    harness.run();
    harness
}

fn sample_probe() -> SidebarProbe {
    SidebarProbe {
        channels: vec![
            camera("Garasi", "AA1111111", true, true),
            camera("Teras", "BB2222222", true, false),
            camera("Halaman", "CC3333333", false, false),
        ],
        selected: Some(0),
        intents: Vec::new(),
    }
}

#[test]
fn sidebar_shows_every_label_of_the_parity_inventory() {
    let harness = sidebar_harness(sample_probe());
    for label in [
        "EZVIZ Live",
        "KAMERA",
        "AKUN",
        "Login ulang",
        "Garasi  (AA1111111 ch1)",
        "Teras  (BB2222222 ch1)",
        "Halaman  (CC3333333 ch1) — offline",
    ] {
        let _ = harness.get_by_label(label);
    }
    assert!(
        harness.query_by_label("Halaman  (CC3333333 ch1)").is_none(),
        "offline row has the suffix"
    );
}

#[test]
fn clicking_a_row_selects_it_and_double_clicking_toggles() {
    let mut harness = sidebar_harness(sample_probe());
    harness.get_by_label("Teras  (BB2222222 ch1)").click();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::SelectChannel(1)]);

    // Two clicks 10 ms apart (egui's double-click window is 300 ms).
    let mut harness = sidebar_harness_with_dt(sample_probe(), 0.01);
    let center = harness
        .get_by_label("Garasi  (AA1111111 ch1)")
        .rect()
        .center();
    harness.event(Event::PointerMoved(center));
    harness.step();
    for _ in 0..2 {
        press(&harness, center, true);
        press(&harness, center, false);
        harness.step();
    }
    assert!(
        harness.state().intents.contains(&Intent::ToggleStream),
        "{:?}",
        harness.state().intents
    );
}

#[test]
fn login_ulang_button_emits_relogin() {
    let mut harness = sidebar_harness(sample_probe());
    harness.get_by_label("Login ulang").click();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::Relogin]);
}

// --------------------------------------------------------------- overlay

struct OverlayProbe {
    overlay: Overlay,
    state: AppState,
    intents: Vec<Intent>,
}

fn overlay_harness() -> Harness<'static, OverlayProbe> {
    let mut state = AppState::new();
    state.session = Session::Ready;
    state.channels = sample_probe().channels;
    let probe = OverlayProbe {
        overlay: Overlay::default(),
        state,
        intents: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(vec2(680.0, 560.0))
        .build_ui_state(
            |ui, p: &mut OverlayProbe| {
                theme::apply(ui.ctx());
                let video = ui.max_rect();
                let intents = p.overlay.show(ui.ctx(), video, &p.state, "Garasi");
                p.intents.extend(intents);
            },
            probe,
        );
    harness.run();
    harness
}

#[test]
fn start_button_is_disabled_without_a_selection_and_stop_toggles() {
    let mut harness = overlay_harness();
    assert!(harness.get_by_label("Start").accesskit_node().is_disabled());
    harness.get_by_label("Start").click();
    harness.run();
    assert!(
        harness.state().intents.is_empty(),
        "disabled button emits nothing"
    );

    harness.state_mut().state.selected = Some(0);
    harness.state_mut().state.stream = Stream::Playing;
    harness.run();
    let stop = harness.get_by_label("Stop");
    assert!(!stop.accesskit_node().is_disabled());
    stop.click();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::ToggleStream]);
}

#[test]
fn speed_selector_emits_the_chosen_speed() {
    let mut harness = overlay_harness();
    harness.get_by_role(Role::ComboBox).click();
    harness.run();
    assert!(
        harness.state().intents.is_empty(),
        "opening the list emits nothing"
    );
    harness.get_by_label("7").click_accesskit();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::SetSpeed(7)]);
}

#[test]
fn floating_controls_do_not_overlap_at_the_minimum_window_size() {
    let harness = overlay_harness();
    let start = harness.get_by_label("Start").rect();
    let speed = harness.get_by_role(Role::ComboBox).rect();
    let pad = harness.get_by_label("PTZ bawah kiri").rect();
    assert!(!start.intersects(speed), "{start:?} {speed:?}");
    assert!(!speed.intersects(pad), "{speed:?} {pad:?}");
}

// ----------------------------------------------------------------- login

struct LoginProbe {
    form: LoginForm,
    step: Step<'static>,
    intents: Vec<Intent>,
}

fn login_harness(step: Step<'static>) -> Harness<'static, LoginProbe> {
    let probe = LoginProbe {
        form: LoginForm::default(),
        step,
        intents: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(vec2(600.0, 500.0))
        .build_ui_state(
            |ui, p: &mut LoginProbe| {
                theme::apply(ui.ctx());
                let intents = login::show(ui.ctx(), &mut p.form, p.step);
                p.intents.extend(intents);
            },
            probe,
        );
    harness.run();
    harness
}

#[test]
fn login_submit_moves_the_password_out_of_the_form() {
    let mut harness = login_harness(Step::Credentials);
    harness.get_by_label("Masuk ke EZVIZ");
    let email = harness.get_by_role(Role::TextInput);
    email.focus();
    email.type_text("me@example.com");
    harness.run();
    let password = harness.get_by_role(Role::PasswordInput);
    password.focus();
    password.type_text("hunter2");
    harness.run();
    harness.get_by_label("Masuk").click();
    harness.run();
    assert_eq!(
        harness.state().intents,
        vec![Intent::SubmitLogin {
            email: "me@example.com".into(),
            password: Secret::new("hunter2")
        }]
    );
    assert!(
        harness.state().form.password.is_empty(),
        "password cleared after submit"
    );
    assert_eq!(harness.state().form.email, "me@example.com");
}

#[test]
fn login_cancel_and_busy_state() {
    let mut harness = login_harness(Step::Credentials);
    harness.get_by_label("Batal").click();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::CloseLogin]);

    let mut harness = login_harness(Step::Busy);
    assert!(harness.get_by_label("Masuk").accesskit_node().is_disabled());
    harness.get_by_label("Masuk").click();
    harness.run();
    assert!(harness.state().intents.is_empty());
}

#[test]
fn mfa_step_shows_the_prompt_and_submits_or_cancels_the_code() {
    let mut harness = login_harness(Step::Mfa {
        prompt: "Masukkan kode MFA yang dikirim EZVIZ ke email/HP:",
    });
    harness.get_by_label("Masukkan kode MFA yang dikirim EZVIZ ke email/HP:");
    let field = harness.get_by_role(Role::TextInput);
    field.focus();
    field.type_text("123456");
    harness.run();
    harness.get_by_label("Kirim").click();
    harness.run();
    assert_eq!(
        harness.state().intents,
        vec![Intent::SubmitMfa {
            code: Secret::new("123456")
        }]
    );
    assert!(harness.state().form.code.is_empty());

    harness.state_mut().intents.clear();
    harness.get_by_label("Batal").click();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::CancelMfa]);
}

#[test]
fn notice_modal_dismisses_with_ok() {
    struct NoticeProbe {
        dismissed: bool,
    }
    let mut harness = Harness::builder()
        .with_size(vec2(600.0, 400.0))
        .build_ui_state(
            |ui, p: &mut NoticeProbe| {
                theme::apply(ui.ctx());
                let notice = ezviz_live::state::Notice {
                    title: "Login gagal".into(),
                    text: "salah".into(),
                };
                if login::show_notice(ui.ctx(), &notice).is_some() {
                    p.dismissed = true;
                }
            },
            NoticeProbe { dismissed: false },
        );
    harness.run();
    harness.get_by_label("Login gagal");
    harness.get_by_label("salah");
    harness.get_by_label("OK").click();
    harness.run();
    assert!(harness.state().dismissed);
}

// ----------------------------------------------------------------- video

#[test]
fn video_card_fills_the_available_space() {
    let mut size = egui::Vec2::ZERO;
    let mut harness = Harness::builder()
        .with_size(vec2(640.0, 360.0))
        .build_ui(|ui| {
            size = video::show(ui).size();
        });
    harness.run();
    drop(harness);
    assert!(size.x > 600.0 && size.y > 320.0, "{size:?}");
}
