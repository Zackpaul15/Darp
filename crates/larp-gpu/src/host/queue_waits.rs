//! The waits between queues that the card is given, for the stall report.
//!
//! A stall in which the relay waits on the card is either a queue standing
//! at a wait for a fence that has not come, or a queue running long work.
//! The frame line's "on the GPU" and "busy" do not tell the two apart. So
//! every wait put on a queue of ours for another queue's fence is noted
//! here (the last [`KEPT`] per queue), with how many sends the queue had
//! been given before it ([`Host::card_sent`]'s count, for the two host
//! queues). At a stall, [`report`] says for each host queue how many of its
//! sends the card has run and whether it stands at a wait for the other
//! (the card's clock), and for every queue each noted wait whose fence has
//! not reached it, and whether the queue has run everything before it.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::ID3D12Fence;

/// The queue a wait is put on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Waiter {
    Graphics = 0,
    Compute = 1,
    Copy = 2,
    Present = 3,
    FgCompute = 4,
}

impl Waiter {
    const ALL: [Waiter; 5] = [Waiter::Graphics, Waiter::Compute, Waiter::Copy, Waiter::Present, Waiter::FgCompute];

    /// The host queue for a `crate::queues` index.
    pub(crate) fn host(queue: usize) -> Waiter {
        if queue == crate::queues::COMPUTE { Waiter::Compute } else { Waiter::Graphics }
    }

    fn name(self) -> &'static str {
        match self {
            Waiter::Graphics => "graphics",
            Waiter::Compute => "compute",
            Waiter::Copy => "copy",
            Waiter::Present => "present",
            Waiter::FgCompute => "frame generation compute",
        }
    }

    /// Its `crate::queues` index, for the two host queues.
    fn host_index(self) -> Option<usize> {
        match self {
            Waiter::Graphics => Some(crate::queues::GRAPHICS),
            Waiter::Compute => Some(crate::queues::COMPUTE),
            _ => None,
        }
    }
}

/// Waits kept per queue.
const KEPT: usize = 4;

/// One wait put on a queue.
struct Wait {
    fence: ID3D12Fence,
    what: &'static str,
    value: u64,
    /// The queue's sends before the wait (host queues only).
    before: Option<u64>,
    at: Instant,
}

/// The noted waits per queue, oldest first.
struct Noted([VecDeque<Wait>; 5]);

// SAFETY: D3D12 fences are free-threaded; they are only queried here, under the lock.
unsafe impl Send for Noted {}

static NOTED: Mutex<Noted> = Mutex::new(Noted([const { VecDeque::new() }; 5]));

/// Notes that `queue` was told to wait until `fence` reaches `value`.
/// `what` names the fence. Called next to the queue's `Wait`, after it was
/// put on the queue.
pub(crate) fn noted(host: &super::Host, queue: Waiter, fence: &ID3D12Fence, what: &'static str, value: u64) {
    let before = queue
        .host_index()
        .and_then(|q| host.card_clock().map(|clock| clock.state.lock().unwrap_or_else(|e| e.into_inner()).sent[q]));
    let wait = Wait {
        fence: fence.clone(),
        what,
        value,
        before,
        at: Instant::now(),
    };
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    let kept = &mut noted.0[queue as usize];
    if kept.len() == KEPT {
        kept.pop_front();
    }
    kept.push_back(wait);
}

/// What one noted wait is now: `now` the fence's value, `ran` how many of
/// the queue's sends the card has run (host queues), `ago_ms` since it was
/// put. `None` when the fence has reached the wait.
fn describe(what: &str, value: u64, now: u64, before: Option<u64>, ran: Option<u64>, ago_ms: u128) -> Option<String> {
    if now == u64::MAX {
        return Some(format!("a wait for {what} (put {ago_ms} ms ago): the fence reads all ones, the device is removed"));
    }
    if now >= value {
        return None;
    }
    let place = match (before, ran) {
        (Some(before), Some(ran)) if ran >= before => {
            "the queue has run everything sent before it, so it stands at this wait".to_string()
        }
        (Some(before), Some(ran)) => {
            format!("the queue has not run everything sent before it yet (sends {ran} of {before} run)")
        }
        _ => "whether the queue has reached it is not known".to_string(),
    };
    Some(format!("a wait for {what} to reach {value} (now {now}, put {ago_ms} ms ago) is not met; {place}"))
}

/// For the stall report: for each host queue, its sends run and any wait
/// for the other queue it stands at; for every queue, each noted wait not
/// met. Takes no lock that a stuck thread could hold for long (the card's
/// clock and the notes are tried, not waited for).
pub(crate) fn report() -> Vec<String> {
    let mut lines = Vec::new();
    let Some(host) = super::host() else {
        return lines;
    };
    let mut ran = [None; 2];
    if super::CARD_CLOCK_WATCHED.iter().any(|w| w.load(std::sync::atomic::Ordering::Relaxed))
        && let Some(clock) = host.card_clock()
    {
        match clock.state.try_lock() {
            Ok(state) => {
                for q in [crate::queues::GRAPHICS, crate::queues::COMPUTE] {
                    // SAFETY: a plain query of the clock's fence.
                    let done = unsafe { clock.fences[q].GetCompletedValue() };
                    ran[q] = Some(done);
                    let other = crate::queues::other(q);
                    // SAFETY: a plain query of the other queue's host fence.
                    let other_now = unsafe { clock.host[other].GetCompletedValue() };
                    let held = match state.held[q] {
                        Some(since) => format!(
                            "; stands at a wait for the {} queue for {} ms (its fence at {other_now})",
                            Waiter::host(other).name(),
                            since.elapsed().as_millis()
                        ),
                        None => String::new(),
                    };
                    let idle = match state.idle[q] {
                        Some(since) => format!(", idle for {} ms", since.elapsed().as_millis()),
                        None => String::new(),
                    };
                    lines.push(format!(
                        "card: {} queue: {done} of {} sends run{idle}{held}; waits for the other not yet watched {}",
                        Waiter::host(q).name(),
                        state.sent[q],
                        state.waits[q].len()
                    ));
                }
            }
            Err(_) => lines.push("card: the card's clock is locked".into()),
        }
    }
    let Ok(noted) = NOTED.try_lock() else {
        lines.push("card: the noted waits are locked".into());
        return lines;
    };
    for queue in Waiter::ALL {
        let ran = queue.host_index().and_then(|q| ran[q]);
        for wait in &noted.0[queue as usize] {
            // SAFETY: a plain query of a fence the note holds.
            let now = unsafe { wait.fence.GetCompletedValue() };
            if let Some(text) = describe(wait.what, wait.value, now, wait.before, ran, wait.at.elapsed().as_millis()) {
                lines.push(format!("card: {} queue: {text}", queue.name()));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::describe;

    #[test]
    fn a_met_wait_says_nothing() {
        assert_eq!(describe("x", 5, 5, Some(3), Some(3), 10), None);
        assert_eq!(describe("x", 5, 9, None, None, 10), None);
    }

    #[test]
    fn an_unmet_wait_with_everything_before_it_run_stands_there() {
        let text = describe("the compute queue's fence", 7, 6, Some(40), Some(40), 1200).unwrap();
        assert!(text.contains("to reach 7 (now 6"), "{text}");
        assert!(text.contains("stands at this wait"), "{text}");
    }

    #[test]
    fn an_unmet_wait_behind_unrun_work_says_so() {
        let text = describe("the copy queue's fence", 7, 6, Some(40), Some(38), 50).unwrap();
        assert!(text.contains("sends 38 of 40 run"), "{text}");
        assert!(!text.contains("stands at"), "{text}");
    }

    #[test]
    fn an_unmet_wait_on_a_queue_without_a_count_says_it_is_not_known() {
        let text = describe("frame generation's present fence", 3, 2, None, None, 5).unwrap();
        assert!(text.contains("not known"), "{text}");
    }

    /// On the real device: a noted wait whose fence is behind shows in the
    /// report, and leaves it once the fence reaches the value. Noted on the
    /// present queue without putting the wait on it, so no queue other
    /// tests use is held.
    #[test]
    fn the_report_names_an_unmet_wait_until_its_fence_comes() {
        use windows::Win32::Graphics::Direct3D12::{D3D12_FENCE_FLAG_NONE, ID3D12Fence};
        let host = super::super::host().expect("a D3D12 device");
        // SAFETY: a plain fence on our device.
        let fence: ID3D12Fence = unsafe { host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let what = "the queue_waits test's fence";
        super::noted(host, super::Waiter::Present, &fence, what, 1);
        let lines = super::report();
        let line = lines.iter().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{lines:#?}"));
        assert!(line.starts_with("card: present queue: "), "{line}");
        assert!(line.contains("to reach 1 (now 0"), "{line}");
        assert!(line.contains("not known"), "{line}");
        // SAFETY: a CPU signal of our own fence.
        unsafe { fence.Signal(1) }.unwrap();
        let lines = super::report();
        assert!(!lines.iter().any(|l| l.contains(what)), "{lines:#?}");
    }

    #[test]
    fn a_removed_device_is_named() {
        let text = describe("x", 3, u64::MAX, Some(1), Some(1), 5).unwrap();
        assert!(text.contains("device is removed"), "{text}");
    }
}
