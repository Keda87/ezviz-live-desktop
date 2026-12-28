//! Widget-level UI tests: each building block runs alone in a kittest harness.

use std::time::Instant;

use egui::{Event, Modifiers, PointerButton, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use ezviz_live::state::{
    AppState, Channel, Effect, Input, Intent, PlayerEvent, PtzDirection, Request, Secret, Session,
    Stream, reduce, text,
};
use ezviz_live::ui::login::{self, LoginForm, Step};
use ezviz_live::ui::overlay::Overlay;
use ezviz_live::ui::ptz::Joystick;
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
    pad: Joystick,
    enabled: bool,
    intents: Vec<Intent>,
}

fn pad_harness(enabled: bool) -> Harness<'static, PadProbe> {
    let probe = PadProbe {
        pad: Joystick::default(),
        enabled,
        intents: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(vec2(320.0, 240.0))
        .build_ui_state(
            |ui, probe: &mut PadProbe| {
                theme::apply(ui.ctx());
                let intent = probe.pad.show(ui, probe.enabled, 4);
                probe.intents.extend(intent);
            },
            probe,
        );
    harness.run();
    harness
}

fn move_to(harness: &mut Harness<'_, PadProbe>, pos: Pos2) {
    harness.event(Event::PointerMoved(pos));
    harness.step();
    harness.step();
}

fn grab(harness: &mut Harness<'_, PadProbe>) -> Pos2 {
    let center = harness.get_by_label("Joystick PTZ").rect().center();
    move_to(harness, center);
    press(harness, center, true);
    harness.step();
    center
}

fn drive(direction: PtzDirection) -> Intent {
    Intent::PtzDrive {
        direction,
        speed: 4,
    }
}

#[test]
fn drag_starts_changes_sector_and_release_outside_stops() {
    let mut harness = pad_harness(true);
    let center = grab(&mut harness);
    assert!(
        harness.state().intents.is_empty(),
        "centre is the dead zone"
    );

    move_to(&mut harness, center - vec2(0.0, 60.0));
    assert_eq!(harness.state().intents, vec![drive(PtzDirection::Up)]);
    move_to(&mut harness, center + vec2(60.0, 0.0));
    assert_eq!(
        harness.state().intents,
        vec![drive(PtzDirection::Up), drive(PtzDirection::Right)]
    );

    let outside = Pos2::new(310.0, center.y);
    move_to(&mut harness, outside);
    assert!(harness.state().pad.held());
    press(&harness, outside, false);
    harness.step();
    assert_eq!(harness.state().intents.len(), 3);
    assert_eq!(harness.state().intents[2], Intent::PtzRelease);
    assert!(!harness.state().pad.held());
}

#[test]
fn returning_to_the_dead_zone_stops_while_still_held() {
    let mut harness = pad_harness(true);
    let center = grab(&mut harness);
    move_to(&mut harness, center - vec2(60.0, 0.0));
    move_to(&mut harness, center);
    assert_eq!(
        harness.state().intents,
        vec![drive(PtzDirection::Left), Intent::PtzRelease]
    );
    assert!(harness.state().pad.held());
}

#[test]
fn a_disabled_joystick_never_moves_and_disabling_releases() {
    let mut harness = pad_harness(false);
    let center = grab(&mut harness);
    move_to(&mut harness, center - vec2(0.0, 60.0));
    press(&harness, center, false);
    harness.step();
    assert!(harness.state().intents.is_empty());

    harness.state_mut().enabled = true;
    harness.step();
    let center = grab(&mut harness);
    move_to(&mut harness, center + vec2(0.0, 60.0));
    harness.state_mut().enabled = false;
    harness.step();
    harness.step();
    assert_eq!(
        harness.state().intents,
        vec![drive(PtzDirection::Down), Intent::PtzRelease]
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
        armed: false,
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
                    history_tab: None,
                };
                let intents = sidebar::show(ui, &view, |_| {});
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
    live_name: &'static str,
    intents: Vec<Intent>,
}

fn overlay_harness() -> Harness<'static, OverlayProbe> {
    let mut state = AppState::new();
    state.session = Session::Ready;
    state.channels = sample_probe().channels;
    let probe = OverlayProbe {
        overlay: Overlay::default(),
        state,
        live_name: "Garasi",
        intents: Vec::new(),
    };
    let mut harness = Harness::builder()
        .with_size(vec2(680.0, 560.0))
        .build_ui_state(
            |ui, p: &mut OverlayProbe| {
                theme::apply(ui.ctx());
                let video = ui.max_rect();
                let intents = p.overlay.show(ui.ctx(), video, &p.state, p.live_name);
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
fn buffering_shows_only_in_the_live_pill() {
    let mut harness = overlay_harness();
    harness.state_mut().state.stream = Stream::Buffering;
    harness.state_mut().state.status = text::BUFFERING.to_owned();
    harness.run();
    harness.get_by_label("LIVE · Garasi · Buffering...");
    assert!(harness.query_by_label(text::BUFFERING).is_none());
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
    let pad = harness.get_by_label("Joystick PTZ").rect();
    assert!(!start.intersects(speed), "{start:?} {speed:?}");
    assert!(!speed.intersects(pad), "{speed:?} {pad:?}");
}

/// Plays, shows a picture and records, through the real reducer.
fn record(state: &mut AppState) {
    let now = Instant::now();
    state.selected = Some(0);
    let fx = reduce(state, Input::Intent(Intent::ToggleStream), now);
    let Some(Effect::Send(Request { generation, .. })) = fx.last() else {
        panic!("no stream request: {fx:?}");
    };
    let generation = *generation;
    for event in [PlayerEvent::FileLoaded, PlayerEvent::PictureShown] {
        reduce(state, Input::Player { generation, event }, now);
    }
    reduce(state, Input::Intent(Intent::ToggleRecording), now);
}

#[test]
fn a_long_camera_name_leaves_room_for_the_capture_buttons() {
    let mut harness = overlay_harness();
    record(&mut harness.state_mut().state);
    harness.state_mut().state.stream = Stream::Buffering;
    harness.state_mut().live_name =
        "Halaman belakang dekat kolam renang dan garasi mobil sebelah timur rumah";
    harness.run();
    let pill = harness.get_by_label_contains("LIVE · Halaman");
    let shot = harness.get_by_label("Ambil screenshot").rect();
    let stop = harness.get_by_label("Berhenti merekam").rect();
    assert!(
        pill.rect().right() < shot.left(),
        "{:?} {shot:?}",
        pill.rect()
    );
    assert!(shot.right() < stop.left(), "{shot:?} {stop:?}");
    harness.get_by_label_contains("… · Buffering...");
}

#[test]
fn the_record_button_ends_a_running_recording() {
    let mut harness = overlay_harness();
    record(&mut harness.state_mut().state);
    harness.run();
    assert!(harness.query_by_label("Rekam").is_none());
    harness.get_by_label("Berhenti merekam").click();
    harness.run();
    assert_eq!(harness.state().intents, vec![Intent::ToggleRecording]);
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
