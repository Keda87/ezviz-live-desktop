use super::*;
use crate::state::{Channel, Command, PtzAction, PtzDirection, Request, Stream};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
struct Handles {
    sent: Rc<RefCell<Vec<Request>>>,
    inbox: Rc<RefCell<Vec<Response>>>,
    dropped: Rc<Cell<bool>>,
}

struct Fake(Handles);

impl Backend for Fake {
    fn send(&mut self, request: Request) {
        self.0.sent.borrow_mut().push(request);
    }

    fn poll(&mut self) -> Vec<Response> {
        std::mem::take(&mut *self.0.inbox.borrow_mut())
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.0.dropped.set(true);
    }
}

fn camera() -> Channel {
    Channel {
        serial: "AA1111111".into(),
        channel: 1,
        label: "Garasi  (AA1111111 ch1)".into(),
        online: true,
        encrypted: false,
        armed: false,
    }
}

/// A booted app whose channel list is loaded; `sent` holds the LoadChannels.
fn loaded_app() -> (App, Handles, egui::Context) {
    let handles = Handles::default();
    let shared = Handles {
        sent: handles.sent.clone(),
        inbox: handles.inbox.clone(),
        dropped: handles.dropped.clone(),
    };
    let mut app = App::new(Box::new(Fake(shared)), true, Instant::now());
    let ctx = egui::Context::default();
    let generation = handles.sent.borrow()[0].generation;
    handles.inbox.borrow_mut().push(Response {
        generation,
        event: Event::Channels(vec![camera()]),
    });
    app.logic(&ctx, Instant::now());
    (app, handles, ctx)
}

#[test]
fn boot_with_token_requests_channels_and_logic_applies_the_answer() {
    let (app, handles, _) = loaded_app();
    assert_eq!(handles.sent.borrow()[0].command, Command::LoadChannels);
    assert_eq!(app.state().channels.len(), 1);
    assert_eq!(app.state().selected, Some(0));
}

#[test]
fn the_d0_player_stub_turns_stream_ready_into_playing() {
    let (mut app, handles, ctx) = loaded_app();
    app.dispatch(Input::Intent(Intent::ToggleStream), Instant::now());
    let generation = handles.sent.borrow().last().unwrap().generation;
    assert!(matches!(
        handles.sent.borrow().last().unwrap().command,
        Command::StartStream { .. }
    ));
    handles.inbox.borrow_mut().push(Response {
        generation,
        event: Event::StreamReady {
            url: "mock://x".into(),
        },
    });
    app.logic(&ctx, Instant::now());
    assert_eq!(app.state().stream, Stream::Playing);
    assert_eq!(app.state().status, "Video tampil.");
}

#[test]
fn startup_deadline_is_enforced_by_logic_with_the_injected_clock() {
    let (mut app, _handles, ctx) = loaded_app();
    let start = Instant::now();
    app.dispatch(Input::Intent(Intent::ToggleStream), start);
    app.logic(&ctx, start + Duration::from_secs(24));
    assert!(matches!(app.state().stream, Stream::Starting { .. }));
    app.logic(&ctx, start + Duration::from_secs(26));
    assert_eq!(app.state().stream, Stream::Idle);
    assert_eq!(app.state().status, "Stream timeout. Lihat log.");
}

#[test]
fn shutdown_sends_ptz_stop_then_stop_stream_then_drops_the_backend() {
    let (mut app, handles, _) = loaded_app();
    let now = Instant::now();
    app.dispatch(Input::Intent(Intent::ToggleStream), now);
    app.dispatch(
        Input::Intent(Intent::PtzDrive {
            direction: PtzDirection::Left,
            speed: 4,
        }),
        now,
    );
    let before = handles.sent.borrow().len();
    assert!(!handles.dropped.get());
    app.shutdown(now);
    let sent = handles.sent.borrow();
    let tail: Vec<&Command> = sent[before..].iter().map(|r| &r.command).collect();
    assert!(
        matches!(
            tail[0],
            Command::Ptz {
                action: PtzAction::Stop,
                ..
            }
        ),
        "{tail:?}"
    );
    assert_eq!(tail[1], &Command::StopStream);
    assert_eq!(tail.len(), 2);
    assert!(
        handles.dropped.get(),
        "backend must be dropped (joined) on shutdown"
    );
}

#[test]
fn focus_loss_while_a_ptz_button_is_held_sends_stop() {
    let (mut app, handles, ctx) = loaded_app();
    app.dispatch(
        Input::Intent(Intent::PtzDrive {
            direction: PtzDirection::Up,
            speed: 4,
        }),
        Instant::now(),
    );
    let before = handles.sent.borrow().len();
    // One real egui pass in which the window reports that it lost focus.
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo {
            focused: Some(false),
            ..Default::default()
        },
    );
    let _output = ctx.run_logic(&raw, |ctx| app.logic(ctx, Instant::now()));
    let sent = handles.sent.borrow();
    assert!(matches!(
        sent[before].command,
        Command::Ptz {
            action: PtzAction::Stop,
            ..
        }
    ));
    assert_eq!(sent.len(), before + 1);
}

#[test]
fn a_frozen_stream_starts_again_under_the_name_of_its_own_camera() {
    let (mut app, handles, ctx) = loaded_app();
    let other = Channel {
        serial: "BB2222222".into(),
        label: "Teras  (BB2222222 ch1)".into(),
        ..camera()
    };
    app.state.channels.push(other);
    let start = Instant::now();
    app.dispatch(Input::Intent(Intent::ToggleStream), start);
    let generation = handles.sent.borrow().last().unwrap().generation;
    handles.inbox.borrow_mut().push(Response {
        generation,
        event: Event::StreamReady {
            url: "mock://AA1111111_1".into(),
        },
    });
    // The player stub loads the file but never shows a picture.
    app.logic(&ctx, start);
    app.dispatch(Input::Intent(Intent::SelectChannel(1)), start);
    app.logic(&ctx, start + crate::state::STALL_LIMIT);
    let sent = handles.sent.borrow();
    let restarted = sent.iter().rev().find_map(|r| match &r.command {
        Command::StartStream { serial, .. } => Some((r.generation, serial.as_str())),
        _ => None,
    });
    let (restarted, serial) = restarted.unwrap();
    assert_ne!(restarted, generation);
    assert_eq!(serial, "AA1111111");
    assert_eq!(app.live_name, "Garasi");
}
