//! App-level UI tests: the real `App` with a `MockBackend` inside a kittest
//! harness. Backend answers arrive from worker threads, so every wait polls
//! `App::logic` with a deadline.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use egui::{Event, Modifiers, PointerButton, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use ezviz_live::app::App;
use ezviz_live::backend::Wake;
use ezviz_live::backend::mock::{MockBackend, MockScript};
use ezviz_live::state::{Generation, Input, Intent, PlayerEvent, Session, Stream};
use ezviz_live::ui::theme;

fn app_harness(script: MockScript, has_token: bool, step_dt: f32) -> Harness<'static, App> {
    let wake: Wake = Arc::new(|| {});
    let backend = MockBackend::new(script, wake).unwrap();
    let app = App::new(Box::new(backend), has_token, Instant::now());
    let mut harness = Harness::builder()
        .with_size(vec2(1360.0, 820.0))
        .with_step_dt(step_dt)
        .with_context_setup(theme::apply)
        .build_ui_state(|ui, app: &mut App| app.draw(ui, Instant::now()), app);
    harness.run();
    harness
}

/// Steps the harness, running `App::logic` first, until `done` holds.
fn settle(harness: &mut Harness<'_, App>, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let ctx = harness.ctx.clone();
        harness.state_mut().logic(&ctx, Instant::now());
        harness.step();
        if done(harness.state()) {
            harness.run(); // draw the final state
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out; status = {:?}",
            harness.state().state().status
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn loaded(app: &App) -> bool {
    app.state().session == Session::Ready && !app.state().channels.is_empty()
}

fn ready_harness() -> Harness<'static, App> {
    let mut harness = app_harness(MockScript::instant(), true, 0.25);
    settle(&mut harness, loaded);
    harness
}

fn press(harness: &Harness<'_, App>, pos: Pos2, pressed: bool) {
    harness.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

const GARASI: &str = "Garasi  (AA1111111 ch1)";
const HALAMAN: &str = "Halaman  (CC3333333 ch1) — offline";

#[test]
fn channel_list_loads_and_the_first_row_is_selected() {
    let harness = ready_harness();
    assert_eq!(harness.state().state().selected, Some(0));
    assert_eq!(
        harness.state().state().status,
        "Siap. Pilih kamera lalu klik Start."
    );
    harness.get_by_label(GARASI);
    harness.get_by_label(HALAMAN);
    harness.get_by_label("Siap. Pilih kamera lalu klik Start.");
    assert!(!harness.get_by_label("Start").accesskit_node().is_disabled());
}

#[test]
fn start_then_stop_walks_through_the_status_sequence() {
    let mut harness = ready_harness();
    harness.get_by_label("Start").click();
    settle(&mut harness, |a| a.state().stream == Stream::Playing);
    assert_eq!(harness.state().state().status, "Video tampil.");
    harness.get_by_label("Stop");
    assert!(harness.query_by_label("Start").is_none());

    harness.get_by_label("Stop").click();
    settle(&mut harness, |a| a.state().stream == Stream::Idle);
    harness.get_by_label("Start");
}

#[test]
fn start_on_an_offline_camera_only_sets_the_status() {
    let mut harness = ready_harness();
    harness.get_by_label(HALAMAN).click();
    harness.run();
    harness.get_by_label("Start").click();
    harness.run();
    assert_eq!(harness.state().state().stream, Stream::Idle);
    harness.get_by_label("Kamera offline.");
}

#[test]
fn start_is_disabled_without_cameras() {
    let script = MockScript {
        channels: Vec::new(),
        ..MockScript::instant()
    };
    let mut harness = app_harness(script, true, 0.25);
    settle(&mut harness, |a| {
        a.state().status == "Tidak ada kamera dengan VTM di akun ini."
    });
    assert!(harness.get_by_label("Start").accesskit_node().is_disabled());
}

#[test]
fn double_clicking_a_row_toggles_the_stream() {
    let mut harness = app_harness(MockScript::instant(), true, 0.01);
    settle(&mut harness, loaded);
    let center = harness.get_by_label(GARASI).rect().center();
    let double_click = |harness: &mut Harness<'_, App>| {
        harness.event(Event::PointerMoved(center));
        harness.step();
        for _ in 0..2 {
            press(harness, center, true);
            press(harness, center, false);
            harness.step();
        }
    };
    double_click(&mut harness);
    settle(&mut harness, |a| a.state().stream == Stream::Playing);
    // Let 0.4 s of egui time pass (its double-click window is 0.3 s).
    for _ in 0..40 {
        harness.step();
    }
    double_click(&mut harness);
    settle(&mut harness, |a| a.state().stream == Stream::Idle);
}

#[test]
fn joystick_release_outside_stops_and_focus_loss_is_not_undone() {
    let mut harness = ready_harness();
    let center = harness.get_by_label("Joystick PTZ").rect().center();
    let drag = |harness: &mut Harness<'_, App>, pos: Pos2| {
        harness.event(Event::PointerMoved(pos));
        harness.step();
        harness.step();
    };
    let outside = Pos2::new(900.0, center.y);

    drag(&mut harness, center);
    press(&harness, center, true);
    harness.step();
    drag(&mut harness, outside);
    assert!(harness.state().state().ptz_held());
    press(&harness, outside, false);
    harness.step();
    assert!(!harness.state().state().ptz_held());

    drag(&mut harness, center);
    press(&harness, center, true);
    harness.step();
    drag(&mut harness, outside);
    harness
        .state_mut()
        .dispatch(Input::Intent(Intent::FocusLost), Instant::now());
    drag(&mut harness, center - vec2(0.0, 60.0));
    assert!(!harness.state().state().ptz_held());
}

#[test]
fn relogin_stops_the_stream_and_cancelling_restores_the_session() {
    let mut harness = ready_harness();
    harness.get_by_label("Start").click();
    settle(&mut harness, |a| a.state().stream == Stream::Playing);
    harness.get_by_label("Login ulang").click();
    harness.run();
    assert_eq!(harness.state().state().stream, Stream::Idle);
    harness.get_by_label("Masuk ke EZVIZ");
    harness.get_by_label("Batal").click();
    harness.run();
    assert!(harness.query_by_label("Masuk ke EZVIZ").is_none());
    assert_eq!(harness.state().state().session, Session::Ready);
    harness.get_by_label(GARASI);
}

fn type_credentials(harness: &mut Harness<'_, App>, password: &str) {
    let email = harness.get_by_role(Role::TextInput);
    email.focus();
    email.type_text("me@example.com");
    harness.run();
    let field = harness.get_by_role(Role::PasswordInput);
    field.focus();
    field.type_text(password);
    harness.run();
    harness.get_by_label("Masuk").click();
}

#[test]
fn login_with_mfa_reaches_the_channel_list_and_clears_the_password() {
    let script = MockScript {
        mfa_code: Some("123456".into()),
        ..MockScript::instant()
    };
    let mut harness = app_harness(script, false, 0.25);
    harness.get_by_label("Masuk ke EZVIZ");
    type_credentials(&mut harness, "hunter2");
    settle(&mut harness, |a| {
        matches!(a.state().session, Session::MfaPending { .. })
    });
    assert!(harness.state().form().password.is_empty());
    harness.get_by_label("Masukkan kode MFA yang dikirim EZVIZ ke email/HP:");

    let code = harness.get_by_role(Role::TextInput);
    code.focus();
    code.type_text("123456");
    harness.run();
    harness.get_by_label("Kirim").click();
    settle(&mut harness, loaded);
    assert!(
        harness.query_by_label("Masuk ke EZVIZ").is_none(),
        "dialog closed after success"
    );
    assert!(harness.state().form().code.is_empty());
    harness.get_by_label(GARASI);
}

#[test]
fn wrong_password_shows_the_error_dialog_and_keeps_the_login_open() {
    let script = MockScript {
        accepted_password: Some("right".into()),
        ..MockScript::instant()
    };
    let mut harness = app_harness(script, false, 0.25);
    type_credentials(&mut harness, "wrong");
    settle(&mut harness, |a| a.state().notice.is_some());
    harness.get_by_label("Login gagal");
    harness.get_by_label("Email atau password salah");
    harness.get_by_label("OK").click();
    harness.run();
    assert!(harness.state().state().notice.is_none());
    harness.get_by_label("Masuk ke EZVIZ");
}

#[test]
fn empty_fields_show_the_required_message() {
    let mut harness = app_harness(MockScript::instant(), false, 0.25);
    harness.get_by_label("Masuk").click();
    harness.run();
    harness.get_by_label("Email dan password harus diisi.");
}

#[test]
fn cancelling_the_startup_login_leaves_login_ulang_working() {
    let mut harness = app_harness(MockScript::instant(), false, 0.25);
    harness.get_by_label("Batal").click();
    harness.run();
    assert!(harness.query_by_label("Masuk ke EZVIZ").is_none());
    harness.get_by_label("Login ulang").click();
    harness.run();
    harness.get_by_label("Masuk ke EZVIZ");
}

#[test]
fn cancelling_the_login_dialog_clears_the_typed_password() {
    let mut harness = ready_harness();
    harness.get_by_label("Login ulang").click();
    harness.run();
    let field = harness.get_by_role(Role::PasswordInput);
    field.focus();
    field.type_text("hunter2");
    harness.run();
    assert_eq!(harness.state().form().password, "hunter2");
    assert!(!format!("{:?}", harness.state().form()).contains("hunter2"));
    harness.get_by_label("Batal").click();
    harness.run();
    assert!(harness.state().form().password.is_empty());
}

#[test]
fn capture_buttons_wait_for_the_picture_and_report_failures() {
    let mut harness = ready_harness();
    assert!(harness.query_by_label("Rekam").is_none());
    harness.get_by_label("Start").click();
    settle(&mut harness, |a| a.state().stream == Stream::Playing);
    for label in ["Rekam", "Ambil screenshot"] {
        assert!(harness.get_by_label(label).accesskit_node().is_disabled());
    }

    // Without a player nothing can be captured, so both report a failure.
    // Generation 2 loaded the channels, 3 is the stream.
    let generation = Generation(3);
    let event = PlayerEvent::PictureShown;
    harness
        .state_mut()
        .dispatch(Input::Player { generation, event }, Instant::now());
    harness.run();
    harness.get_by_label("Ambil screenshot").click();
    harness.run();
    harness.get_by_label("Screenshot gagal. Lihat log.");
    harness.get_by_label("Rekam").click();
    harness.run();
    harness.get_by_label("Rekaman gagal. Lihat log.");
    assert!(harness.query_by_label("Berhenti merekam").is_none());
}

#[test]
fn hiding_the_sidebar_keeps_the_controls_and_it_can_be_shown_again() {
    let mut harness = ready_harness();
    harness.get_by_label("Sembunyikan sidebar").click();
    harness.run();
    assert!(harness.query_by_label(GARASI).is_none());
    assert!(harness.query_by_label("Login ulang").is_none());
    harness.get_by_label("Start");
    harness.get_by_label("Joystick PTZ");
    harness.get_by_label("Tampilkan sidebar").click();
    harness.run();
    harness.get_by_label(GARASI);
}
