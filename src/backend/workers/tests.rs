use super::*;
use crate::state::{Generation, PtzCommand};
use std::thread;
use std::time::Instant;

fn request(n: u64, command: Command) -> Request {
    Request {
        generation: Generation(n),
        command,
    }
}

fn ptz(serial: &str, action: PtzAction) -> Command {
    Command::Ptz {
        serial: serial.to_owned(),
        channel: 1,
        commands: &[PtzCommand::Up],
        action,
        speed: 4,
    }
}

#[test]
fn sleep_runs_to_completion_when_not_cancelled() {
    let token = CancelToken::new();
    let started = Instant::now();
    assert!(!token.sleep(Duration::from_millis(30)));
    assert!(started.elapsed() >= Duration::from_millis(30));
    assert!(!token.is_cancelled());
}

#[test]
fn cancel_wakes_a_long_sleep_immediately() {
    let token = CancelToken::new();
    let sleeper = {
        let token = token.clone();
        thread::spawn(move || token.sleep(Duration::from_secs(60)))
    };
    thread::sleep(Duration::from_millis(20));
    let started = Instant::now();
    token.cancel();
    assert!(sleeper.join().unwrap());
    assert!(started.elapsed() < Duration::from_secs(2));
    // Once cancelled, sleeping and waiting return at once.
    assert!(token.sleep(Duration::from_secs(60)));
    token.wait();
}

#[test]
fn queue_is_fifo_and_pop_blocks_until_push() {
    let queue = Arc::new(RequestQueue::new(4));
    let consumer = {
        let queue = queue.clone();
        thread::spawn(move || (queue.pop(), queue.pop()))
    };
    thread::sleep(Duration::from_millis(20));
    queue.push(request(1, Command::LoadChannels));
    queue.push(request(2, Command::StopStream));
    let (a, b) = consumer.join().unwrap();
    assert_eq!(a.unwrap().generation, Generation(1));
    assert_eq!(b.unwrap().generation, Generation(2));
}

#[test]
fn close_wakes_a_blocked_pop_and_rejects_pushes() {
    let queue = Arc::new(RequestQueue::new(4));
    let consumer = {
        let queue = queue.clone();
        thread::spawn(move || queue.pop())
    };
    thread::sleep(Duration::from_millis(20));
    queue.close();
    assert_eq!(consumer.join().unwrap(), None);
    assert!(!queue.push(request(1, Command::LoadChannels)));
}

#[test]
fn close_abandons_queued_requests_except_ptz_stops() {
    let queue = RequestQueue::new(4);
    let stop = request(3, ptz("AA1111111", PtzAction::Stop));
    queue.push(request(1, Command::LoadChannels));
    queue.push(request(2, ptz("AA1111111", PtzAction::Start)));
    queue.push(stop.clone());
    queue.close();
    assert_eq!(queue.pop(), Some(stop));
    assert_eq!(queue.pop(), None);
}

#[test]
fn repeated_identical_ptz_start_is_coalesced() {
    let queue = RequestQueue::new(8);
    let start = request(1, ptz("AA1111111", PtzAction::Start));
    assert!(queue.push(start.clone()));
    assert!(queue.push(start.clone()));
    assert_eq!(queue.len(), 1);
    // A STOP in between breaks the run.
    assert!(queue.push(request(1, ptz("AA1111111", PtzAction::Stop))));
    assert!(queue.push(start));
    assert_eq!(queue.len(), 3);
}

#[test]
fn full_queue_drops_the_oldest_ptz_start_first() {
    let queue = RequestQueue::new(3);
    queue.push(request(1, Command::LoadChannels));
    queue.push(request(2, ptz("AA1111111", PtzAction::Start)));
    queue.push(request(3, ptz("AA1111111", PtzAction::Stop)));
    assert!(queue.push(request(4, ptz("BB2222222", PtzAction::Stop))));
    assert_eq!(queue.len(), 3);
    let generations: Vec<u64> = (0..3).map(|_| queue.pop().unwrap().generation.0).collect();
    assert_eq!(
        generations,
        vec![1, 3, 4],
        "the START (2) was evicted, STOPs kept"
    );
}

#[test]
fn full_queue_without_starts_never_drops_a_stop_without_an_equivalent() {
    let queue = RequestQueue::new(2);
    queue.push(request(1, Command::LoadChannels));
    queue.push(request(2, ptz("AA1111111", PtzAction::Stop)));
    // A STOP for another camera finds no room and is rejected, not swapped in.
    assert!(!queue.push(request(3, ptz("BB2222222", PtzAction::Stop))));
    // A STOP for the same camera replaces the older equivalent STOP.
    assert!(queue.push(request(4, ptz("AA1111111", PtzAction::Stop))));
    let generations: Vec<u64> = (0..2).map(|_| queue.pop().unwrap().generation.0).collect();
    assert_eq!(generations, vec![1, 4]);
}

#[test]
fn full_queue_rejects_a_ptz_start_when_nothing_is_evictable() {
    let queue = RequestQueue::new(1);
    queue.push(request(1, Command::LoadChannels));
    assert!(!queue.push(request(2, ptz("AA1111111", PtzAction::Start))));
    assert_eq!(queue.len(), 1);
}

#[test]
fn latest_stream_command_replaces_queued_ones_and_a_stop_is_never_rejected() {
    let start = |n| {
        request(
            n,
            Command::StartStream {
                serial: "AA1111111".into(),
                channel: 1,
                decrypt: false,
            },
        )
    };
    let queue = RequestQueue::latest_stream_wins(2);
    for n in 1..=50 {
        assert!(queue.push(start(n)));
        assert!(queue.push(request(n, Command::StopStream)));
    }
    assert_eq!(queue.len(), 1, "only the latest command is kept");
    assert_eq!(queue.pop(), Some(request(50, Command::StopStream)));
    // The worker can never end on an unpaired Start whose Stop was lost.
    assert!(queue.push(start(51)));
    assert!(queue.push(request(51, Command::StopStream)));
    assert_eq!(queue.pop(), Some(request(51, Command::StopStream)));
}
