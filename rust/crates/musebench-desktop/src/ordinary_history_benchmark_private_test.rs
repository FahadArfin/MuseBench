//! Private Windows GPUI window. The normal saved-history page and list paths
//! render in-memory fixtures. No disk reads, network or agent turns are timed.
use super::*;
use crate::ordinary_startup_view::local_cli::private_window::{run_window, write_new};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use windows::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

const PAGE_SIZE: usize = 40;
const PAGES: usize = 250;
const WARMUP: usize = 12;
const SCROLLS: usize = 120;

fn memory() -> Value {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of_val(&counters) as u32;
    counters.cb = size;
    // K32 accepts the extended structure via its common prefix and byte size.
    unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size)
            .ok()
            .expect("process memory counters");
    }
    json!({
        "private_bytes": counters.PrivateUsage,
        "working_set_bytes": counters.WorkingSetSize,
        "process_peak_working_set_bytes": counters.PeakWorkingSetSize,
    })
}

fn summary(mut times: Vec<u64>) -> Value {
    times.sort_unstable();
    let percentile = |p: usize| times[(times.len() * p).div_ceil(100) - 1];
    json!({
        "samples": times.len(),
        "p50_us": percentile(50),
        "p95_us": percentile(95),
        "p99_us": percentile(99),
        "max_us": times.last(),
    })
}

fn page(index: usize) -> History {
    let messages = (index * PAGE_SIZE..(index + 1) * PAGE_SIZE)
        .map(|n| {
            let user = n % 2 == 0;
            let text = if user {
                format!("Review note {n} and summarize the changes.")
            } else {
                format!(
                    "**Note {n}**\n\n{}\n\n- Check the title\n- Review the `draft` text",
                    "A short paragraph of synthetic text for layout. ".repeat(1 + n % 9)
                )
            };
            serde_json::from_value(json!({
                "id": format!("row-{n}"), "revision": "ab".repeat(32),
                "role": if user { "user" } else { "assistant" },
                "textLength": text.encode_utf16().count(), "text": text, "offset": 0,
            }))
            .unwrap()
        })
        .collect();
    History {
        messages,
        before: None,
        after: None,
        context_usage: None,
    }
}

struct Benchmark {
    baseline: Value,
    full_window: Option<Value>,
    after_pages: Option<Value>,
    apply: Vec<u64>,
    scroll: Vec<u64>,
    step: usize,
    previous: Option<(usize, Instant)>,
}

impl Benchmark {
    fn advance(
        mut self,
        view: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        // Use GPUI frame callbacks instead of the private harness's 75ms poll.
        // Intervals include frame pacing and scheduling, not just CPU work.
        let now = Instant::now();
        let state = view.history_viewport.state.clone();
        if self.apply.len() < PAGES {
            for _ in 0..5 {
                let index = self.apply.len();
                let fixture = page(index);
                let start = Instant::now();
                view.apply_saved_history(fixture, false, index > 0, None);
                self.apply.push(start.elapsed().as_micros() as u64);
                assert_eq!(view.messages.len(), ((index + 1) * PAGE_SIZE).min(600));
            }
            if self.apply.len() * PAGE_SIZE == 600 {
                self.full_window = Some(memory());
            }
        } else {
            if let Some((row, start)) = self.previous {
                if self.step > WARMUP {
                    assert_eq!(state.logical_scroll_top().item_ix, row);
                    assert!(
                        state
                            .bounds_for_item(row)
                            .is_some_and(|b| b.size.height > px(0.))
                    );
                    self.scroll
                        .push(now.duration_since(start).as_micros() as u64);
                }
            } else {
                self.after_pages = Some(memory());
                assert_eq!(view.messages.last().unwrap().id, "row-9999");
                view.history_viewport.set_reading_pause(true);
            }
            if self.scroll.len() == SCROLLS {
                let retained = view.messages.iter().map(Message::size).sum::<usize>();
                assert!(retained <= 2 * 1024 * 1024);
                write_new(
                    Path::new("observed.json"),
                    &json!({
                        "input_rows": PAGES * PAGE_SIZE,
                        "retained_rows": view.messages.len(),
                        "estimated_retained_message_bytes": retained,
                        "baseline": self.baseline,
                        "at_first_full_window": self.full_window,
                        "after_paging": self.after_pages,
                        "after_scroll": memory(),
                        "page_apply": summary(self.apply),
                        "scroll": summary(self.scroll),
                        "measurement": "GPUI debug window, one row per frame, callback intervals including pacing",
                    }),
                );
                return;
            }
            let row = 500 - self.step;
            self.previous = Some((row, Instant::now()));
            self.step += 1;
            state.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
        let weak = cx.entity().downgrade();
        w.on_next_frame(move |w, cx| {
            weak.update(cx, |view, cx| self.advance(view, w, cx))
                .unwrap();
        });
    }
}

pub(in crate::ordinary_startup_view) fn run(saved: SavedWorkspace, run: PathBuf) {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut started = false;
    run_window(
        saved,
        run,
        |_, _, _| {},
        move |view, w, cx| {
            if Instant::now() > deadline {
                return Err("Native history benchmark timed out".into());
            }
            if !started && !view.busy() && !view.loading && w.is_visible() {
                started = true;
                Benchmark {
                    baseline: memory(),
                    full_window: None,
                    after_pages: None,
                    apply: Vec::with_capacity(PAGES),
                    scroll: Vec::with_capacity(SCROLLS),
                    step: 0,
                    previous: None,
                }
                .advance(view, w, cx);
            }
            Ok(Path::new("observed.json").is_file())
        },
    );
}
