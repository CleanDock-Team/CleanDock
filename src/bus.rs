//! Central event bus. Every subsystem publishes here; the UI subscribes.
//!
//! Compatible with existing code: `Event`, `Bus::new()`, `Bus::sender()` and
//! `Bus::subscribe()` behave as before. On top of that:
//!
//! * **Late-subscriber state.** A small cache tap remembers the latest value of
//!   every *state* event (power, audio, network, windows, theme, …). A panel that
//!   opens late calls [`Bus::subscription_with_state`] and immediately receives
//!   the current state instead of waiting for the next change.
//! * **Lag-safe subscriptions.** A plain `broadcast::Receiver` silently loses
//!   events when it falls behind, which is a correctness bug for "latest value"
//!   state. [`Subscription`] counts the loss and re-delivers the cached state so
//!   the consumer converges again.
//! * **Filtering.** `subscription().only(&[EventKind::Net, EventKind::Power])`
//!   skips everything else without matching on it by hand.
//! * **Frame-loop friendly.** `try_recv()` / `drain()` for UI code, `recv().await`
//!   for tasks, `blocking_recv()` for plain threads.
//! * `Event::kind()` is an exhaustive match, so adding a variant is a compile
//!   error until it is classified, so a new event can't silently skip the cache.
//!
//! Caveat: the cache tap is itself a receiver. `Sender::receiver_count()`
//! therefore includes it; use [`Bus::listeners`] for "is anyone actually listening".

// Most of the richer API (subscriptions, filtering, cached state, stats) is not
// called by the rest of the app yet, and everything else in this module only
// exists to support it, so rustc flags the whole chain as dead code. Remove this
// once the UI starts using `Bus::subscription*`.
#![allow(dead_code)]

use crate::types::*;
use std::{
    collections::VecDeque,
    fmt,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::broadcast::{
    self,
    error::{RecvError, TryRecvError},
};

const DEFAULT_CAPACITY: usize = 512;

#[derive(Clone, Debug)]
pub enum Event {
    Windows(Arc<Snapshot>),
    Power(PowerState),
    Audio(AudioState),
    Net(NetState),
    WifiList(WifiList),
    BluetoothList(BluetoothList),
    Launcher(Vec<LauncherEntry>),
    FileSearch(FileSearchResult),
    AudioOutputs(Vec<AudioOutput>),
    Radios(crate::platform::radios::RadioSnapshot),
    Brightness(usize, Option<u8>),
    Notice(String),
    Theme {
        light: bool,
    },
    Icon {
        key: String,
        size: [usize; 2],
        rgba: Arc<Vec<u8>>,
    },
    BatteryHealth(Option<u8>),
    ClickAway,
    Shortcut(crate::shortcuts::ShortcutAction),
    WindowsKeyError(String),
    UpdateStatus(crate::update_state::Status),
    TaskbarConflicts(crate::platform::compatibility::Report),
    /// Another application's window began to minimize (its native handle).
    Minimizing(isize),
}

// ───────────────────────────── event classification ─────────────────────────────

/// Payload-free discriminant of [`Event`], used for filtering and caching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum EventKind {
    Windows,
    Power,
    Audio,
    Net,
    WifiList,
    BluetoothList,
    Launcher,
    FileSearch,
    AudioOutputs,
    Radios,
    Brightness,
    Notice,
    Theme,
    Icon,
    BatteryHealth,
    ClickAway,
    Shortcut,
    WindowsKeyError,
    UpdateStatus,
    TaskbarConflicts,
    Minimizing,
}

// Kinds are bit positions in a u32 mask and indexes into the cache.
const _: () = assert!(EventKind::Minimizing as usize + 1 == EventKind::COUNT);
const _: () = assert!(EventKind::COUNT <= 32);

impl EventKind {
    pub const COUNT: usize = 21;

    const fn bit(self) -> u32 {
        1 << (self as u8)
    }

    /// State events describe "how things are now": only the latest matters, so
    /// they are cached and replayed to late or lagging subscribers. Everything
    /// else is a one-shot occurrence (a click, a notice, a search result for a
    /// query that may already be stale) or unbounded (icons per key).
    pub const fn is_sticky(self) -> bool {
        matches!(
            self,
            EventKind::Windows
                | EventKind::Power
                | EventKind::Audio
                | EventKind::Net
                | EventKind::WifiList
                | EventKind::BluetoothList
                | EventKind::Launcher
                | EventKind::AudioOutputs
                | EventKind::Radios
                | EventKind::Brightness
                | EventKind::Theme
                | EventKind::BatteryHealth
                | EventKind::UpdateStatus
                | EventKind::TaskbarConflicts
        )
    }
}

impl Event {
    pub fn kind(&self) -> EventKind {
        match self {
            Event::Minimizing(_) => EventKind::Minimizing,
            Event::Windows(_) => EventKind::Windows,
            Event::Power(_) => EventKind::Power,
            Event::Audio(_) => EventKind::Audio,
            Event::Net(_) => EventKind::Net,
            Event::WifiList(_) => EventKind::WifiList,
            Event::BluetoothList(_) => EventKind::BluetoothList,
            Event::Launcher(_) => EventKind::Launcher,
            Event::FileSearch(_) => EventKind::FileSearch,
            Event::AudioOutputs(_) => EventKind::AudioOutputs,
            Event::Radios(_) => EventKind::Radios,
            Event::Brightness(..) => EventKind::Brightness,
            Event::Notice(_) => EventKind::Notice,
            Event::Theme { .. } => EventKind::Theme,
            Event::Icon { .. } => EventKind::Icon,
            Event::BatteryHealth(_) => EventKind::BatteryHealth,
            Event::ClickAway => EventKind::ClickAway,
            Event::Shortcut(_) => EventKind::Shortcut,
            Event::WindowsKeyError(_) => EventKind::WindowsKeyError,
            Event::UpdateStatus(_) => EventKind::UpdateStatus,
            Event::TaskbarConflicts(_) => EventKind::TaskbarConflicts,
        }
    }

    pub fn is_sticky(&self) -> bool {
        self.kind().is_sticky()
    }

    pub fn notice(message: impl Into<String>) -> Self {
        Event::Notice(message.into())
    }
}

// ───────────────────────────── latest-state cache ─────────────────────────────

struct Cache {
    slots: Mutex<[Option<Event>; EventKind::COUNT]>,
}

impl Cache {
    fn new() -> Self {
        Self {
            slots: Mutex::new(std::array::from_fn(|_| None)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, [Option<Event>; EventKind::COUNT]> {
        // A panic elsewhere must not take the whole bus down with it.
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn store(&self, event: &Event) {
        if event.is_sticky() {
            self.lock()[event.kind() as usize] = Some(event.clone());
        }
    }

    fn get(&self, kind: EventKind) -> Option<Event> {
        self.lock()[kind as usize].clone()
    }

    fn snapshot(&self) -> Vec<Event> {
        self.lock().iter().flatten().cloned().collect()
    }
}

#[derive(Default)]
struct Stats {
    seen: AtomicU64,
    tap_lagged: AtomicU64,
}

/// Counters for diagnostics (e.g. a debug overlay).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BusStats {
    /// Receivers other than the internal cache tap.
    pub listeners: usize,
    /// Events the cache tap has observed.
    pub events_seen: u64,
    /// Events the cache tap itself missed because the bus overflowed. A non-zero
    /// value means the cache may be missing a state update; raise the capacity.
    pub tap_lagged: u64,
}

// ───────────────────────────── bus ─────────────────────────────

#[derive(Clone)]
pub struct Bus {
    tx: broadcast::Sender<Event>,
    cache: Arc<Cache>,
    stats: Arc<Stats>,
    /// Whether the cache tap thread is running (it holds one receiver).
    tap: bool,
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Bus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bus").field("stats", &self.stats()).finish()
    }
}

impl Bus {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    /// `capacity` is how many events a slow subscriber may fall behind by
    /// before it starts losing them.
    pub fn with_capacity(capacity: usize) -> Self {
        let (tx, rx) = broadcast::channel(capacity.max(1));
        let cache = Arc::new(Cache::new());
        let stats = Arc::new(Stats::default());
        let tap = spawn_tap(rx, cache.clone(), stats.clone());
        Self {
            tx,
            cache,
            stats,
            tap,
        }
    }

    /// The raw sender, for subsystems that only need to publish.
    pub fn sender(&self) -> broadcast::Sender<Event> {
        self.tx.clone()
    }

    /// A raw receiver. It can silently lose events when it lags; prefer
    /// [`Bus::subscription`] unless you handle `RecvError::Lagged` yourself.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    /// Publishes an event; returns how many receivers it reached.
    pub fn publish(&self, event: Event) -> usize {
        self.tx.send(event).unwrap_or(0)
    }

    pub fn notice(&self, message: impl Into<String>) {
        self.publish(Event::notice(message));
    }

    /// A lag-safe subscription that only sees events from now on.
    pub fn subscription(&self) -> Subscription {
        Subscription::new(self.tx.subscribe(), Some(self.cache.clone()), false)
    }

    /// A lag-safe subscription that first replays the latest state events, so a
    /// late joiner starts with the current picture. Safe against races: the
    /// receiver is created *before* the snapshot is taken, so nothing is lost;
    /// at worst a state event is delivered twice, which is harmless for state.
    pub fn subscription_with_state(&self) -> Subscription {
        Subscription::new(self.tx.subscribe(), Some(self.cache.clone()), true)
    }

    /// The most recent state event of `kind`, if one has been published.
    /// Always `None` for non-sticky kinds.
    pub fn latest(&self, kind: EventKind) -> Option<Event> {
        self.cache.get(kind)
    }

    /// Number of real subscribers (excludes the internal cache tap).
    pub fn listeners(&self) -> usize {
        self.tx.receiver_count().saturating_sub(self.tap as usize)
    }

    pub fn stats(&self) -> BusStats {
        BusStats {
            listeners: self.listeners(),
            events_seen: self.stats.seen.load(Ordering::Relaxed),
            tap_lagged: self.stats.tap_lagged.load(Ordering::Relaxed),
        }
    }
}

/// Dedicated thread that mirrors sticky events into the cache. It works for
/// every publisher, including ones holding a raw `Sender`, and exits when the
/// bus is dropped.
fn spawn_tap(mut rx: broadcast::Receiver<Event>, cache: Arc<Cache>, stats: Arc<Stats>) -> bool {
    std::thread::Builder::new()
        .name("bus-cache".into())
        .spawn(move || loop {
            match rx.blocking_recv() {
                Ok(event) => {
                    stats.seen.fetch_add(1, Ordering::Relaxed);
                    cache.store(&event);
                }
                Err(RecvError::Lagged(n)) => {
                    stats.tap_lagged.fetch_add(n, Ordering::Relaxed);
                }
                Err(RecvError::Closed) => break,
            }
        })
        .is_ok()
}

// ───────────────────────────── subscription ─────────────────────────────

/// A receiver that survives falling behind: lost events are counted, and the
/// cached state is re-delivered so the consumer converges on the truth.
pub struct Subscription {
    rx: broadcast::Receiver<Event>,
    cache: Option<Arc<Cache>>,
    mask: u32,
    /// Events to deliver before reading the channel (initial/resync state).
    pending: VecDeque<Event>,
    lagged: u64,
}

impl Subscription {
    fn new(rx: broadcast::Receiver<Event>, cache: Option<Arc<Cache>>, prime: bool) -> Self {
        let pending = match (&cache, prime) {
            (Some(cache), true) => cache.snapshot().into(),
            _ => VecDeque::new(),
        };
        Self {
            rx,
            cache,
            mask: u32::MAX,
            pending,
            lagged: 0,
        }
    }

    /// Only deliver events of these kinds.
    pub fn only(mut self, kinds: &[EventKind]) -> Self {
        self.mask = kinds.iter().fold(0, |m, k| m | k.bit());
        self.pending.retain(|e| self.mask & e.kind().bit() != 0);
        self
    }

    /// Total events this subscriber has missed by lagging (their state, if any,
    /// was re-delivered from the cache).
    pub fn lagged(&self) -> u64 {
        self.lagged
    }

    fn wants(&self, event: &Event) -> bool {
        self.mask & event.kind().bit() != 0
    }

    fn on_lag(&mut self, missed: u64) {
        self.lagged += missed;
        if let Some(cache) = &self.cache {
            let mask = self.mask;
            self.pending.extend(
                cache
                    .snapshot()
                    .into_iter()
                    .filter(|e| mask & e.kind().bit() != 0),
            );
        }
    }

    /// Next event without waiting. For UI frame loops: call until `None`.
    pub fn try_recv(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            match self.rx.try_recv() {
                Ok(event) if self.wants(&event) => return Some(event),
                Ok(_) => {}
                Err(TryRecvError::Lagged(n)) => self.on_lag(n),
                Err(TryRecvError::Empty | TryRecvError::Closed) => return None,
            }
        }
    }

    /// Everything currently available, in order.
    pub fn drain(&mut self) -> Vec<Event> {
        std::iter::from_fn(|| self.try_recv()).collect()
    }

    /// Next event, waiting if necessary. `None` once the bus is gone.
    pub async fn recv(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            match self.rx.recv().await {
                Ok(event) if self.wants(&event) => return Some(event),
                Ok(_) => {}
                Err(RecvError::Lagged(n)) => self.on_lag(n),
                Err(RecvError::Closed) => return None,
            }
        }
    }

    /// Like [`recv`](Self::recv) for plain threads. Don't call from async code.
    pub fn blocking_recv(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            match self.rx.blocking_recv() {
                Ok(event) if self.wants(&event) => return Some(event),
                Ok(_) => {}
                Err(RecvError::Lagged(n)) => self.on_lag(n),
                Err(RecvError::Closed) => return None,
            }
        }
    }
}

// ───────────────────────────── tests ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The cache is filled by a background thread; wait for it to catch up.
    fn wait_until(mut done: impl FnMut() -> bool) {
        for _ in 0..300 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for the bus cache");
    }

    #[test]
    fn classification() {
        assert_eq!(Event::notice("x").kind(), EventKind::Notice);
        assert!(!Event::notice("x").is_sticky());
        assert!(!Event::ClickAway.is_sticky());
        assert!(Event::Brightness(0, None).is_sticky());
        assert!(Event::Theme { light: true }.is_sticky());
        assert!(!EventKind::Icon.is_sticky()); // unbounded per-key: never cached
    }

    #[test]
    fn late_subscriber_gets_only_the_latest_state() {
        let bus = Bus::new();
        bus.publish(Event::Brightness(0, Some(50)));
        bus.publish(Event::Brightness(0, Some(60)));
        wait_until(|| {
            matches!(
                bus.latest(EventKind::Brightness),
                Some(Event::Brightness(0, Some(60)))
            )
        });

        let mut sub = bus.subscription_with_state();
        assert!(matches!(
            sub.try_recv(),
            Some(Event::Brightness(0, Some(60)))
        ));
        assert!(sub.try_recv().is_none());

        // A plain subscription starts empty.
        assert!(bus.subscription().try_recv().is_none());
    }

    #[test]
    fn raw_senders_feed_the_cache_too() {
        let bus = Bus::new();
        let raw = bus.sender(); // what subsystems like the network watcher hold
        let _ = raw.send(Event::Theme { light: true });
        wait_until(|| bus.latest(EventKind::Theme).is_some());
        assert!(matches!(
            bus.latest(EventKind::Theme),
            Some(Event::Theme { light: true })
        ));
    }

    #[test]
    fn lagging_subscriber_is_resynced_from_the_cache() {
        let bus = Bus::with_capacity(4);
        bus.publish(Event::Theme { light: true });
        wait_until(|| bus.latest(EventKind::Theme).is_some());

        let mut sub = bus.subscription();
        for i in 0..20 {
            bus.publish(Event::notice(i.to_string())); // overflows the 4-slot buffer
        }
        let events = sub.drain();
        assert!(sub.lagged() > 0);
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::Theme { light: true })));
    }

    #[test]
    fn filters_by_kind() {
        let bus = Bus::new();
        let mut sub = bus.subscription().only(&[EventKind::Theme]);
        bus.publish(Event::notice("ignored"));
        bus.publish(Event::Theme { light: false });
        bus.publish(Event::ClickAway);
        let events = sub.drain();
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], Event::Theme { light: false }));
    }

    #[test]
    fn listeners_exclude_the_cache_tap() {
        let bus = Bus::new();
        assert_eq!(bus.listeners(), 0);
        let _a = bus.subscription();
        let _b = bus.subscribe();
        assert_eq!(bus.listeners(), 2);
        assert_eq!(bus.publish(Event::ClickAway), 3); // 2 listeners + the tap
    }

    #[tokio::test]
    async fn async_recv_delivers_in_order() {
        let bus = Bus::new();
        let mut sub = bus.subscription();
        bus.publish(Event::notice("a"));
        bus.publish(Event::notice("b"));
        assert!(matches!(sub.recv().await, Some(Event::Notice(s)) if s == "a"));
        assert!(matches!(sub.recv().await, Some(Event::Notice(s)) if s == "b"));
    }
}
