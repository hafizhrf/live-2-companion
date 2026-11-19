//! Gaming Mode / hard hibernation.
//!
//! Every heavy part of the app is a [`Service`] registered here. Hibernating suspends them in
//! reverse registration order (widget window first, later: Claude CLI, TTS server), leaving only
//! the Rust core + tray icon alive. Restoring resumes them in order.
//!
//! Transitions run on a worker thread (never on the main thread) because closing and recreating
//! webviews must be able to dispatch to the event loop without deadlocking.

use crate::tray;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Hotkey, tray, or context menu. Only a manual action restores it.
    Manual,
    /// Fullscreen/game detection. Restores automatically when the game ends.
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Active,
    Hibernated(Reason),
}

#[derive(Debug, Clone, Copy)]
pub enum Action {
    Toggle,
    Hibernate(Reason),
    Restore(Reason),
}

pub trait Service: Send + Sync {
    fn name(&self) -> &'static str;
    fn suspend(&self, app: &AppHandle) -> Result<(), String>;
    fn resume(&self, app: &AppHandle) -> Result<(), String>;
}

pub struct Hibernation {
    mode: Mutex<Mode>,
    services: Mutex<Vec<Arc<dyn Service>>>,
    /// Serializes transitions. Never taken on the main thread.
    transition: Mutex<()>,
    /// Last result of the fullscreen/game detector.
    pub fullscreen_now: AtomicBool,
    /// Set when the user manually restores while a game is still fullscreen, so the detector
    /// does not immediately hibernate again. Cleared once fullscreen ends.
    pub auto_suppressed: AtomicBool,
}

impl Hibernation {
    pub fn new() -> Self {
        Self {
            mode: Mutex::new(Mode::Active),
            services: Mutex::new(Vec::new()),
            transition: Mutex::new(()),
            fullscreen_now: AtomicBool::new(false),
            auto_suppressed: AtomicBool::new(false),
        }
    }

    pub fn register(&self, service: Arc<dyn Service>) {
        self.services.lock().unwrap().push(service);
    }

    pub fn mode(&self) -> Mode {
        *self.mode.lock().unwrap()
    }

    fn set_mode(&self, app: &AppHandle, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
        tray::update(app, mode);
    }

    fn run(&self, app: &AppHandle, action: Action) {
        let _guard = self.transition.lock().unwrap();
        match (action, self.mode()) {
            (Action::Toggle, Mode::Active) => self.hibernate(app, Reason::Manual),
            (Action::Hibernate(reason), Mode::Active) => self.hibernate(app, reason),
            // A manual request while auto-hibernated "pins" the hibernation.
            (Action::Hibernate(Reason::Manual), Mode::Hibernated(Reason::Auto)) => {
                self.set_mode(app, Mode::Hibernated(Reason::Manual))
            }
            (Action::Toggle, Mode::Hibernated(_)) => self.restore(app, Reason::Manual),
            (Action::Restore(Reason::Manual), Mode::Hibernated(_)) => self.restore(app, Reason::Manual),
            (Action::Restore(Reason::Auto), Mode::Hibernated(Reason::Auto)) => self.restore(app, Reason::Auto),
            _ => {}
        }
    }

    fn hibernate(&self, app: &AppHandle, reason: Reason) {
        let started = std::time::Instant::now();
        let services = self.services.lock().unwrap().clone();
        for service in services.iter().rev() {
            if let Err(e) = service.suspend(app) {
                eprintln!("[hibernate] suspend {} failed: {e}", service.name());
            }
        }
        self.set_mode(app, Mode::Hibernated(reason));
        eprintln!("[hibernate] hibernated ({reason:?}) in {:?}", started.elapsed());
    }

    fn restore(&self, app: &AppHandle, reason: Reason) {
        let started = std::time::Instant::now();
        if reason == Reason::Manual && self.fullscreen_now.load(Ordering::Acquire) {
            self.auto_suppressed.store(true, Ordering::Release);
        }
        let services = self.services.lock().unwrap().clone();
        for service in services.iter() {
            if let Err(e) = service.resume(app) {
                eprintln!("[hibernate] resume {} failed: {e}", service.name());
            }
        }
        self.set_mode(app, Mode::Active);
        eprintln!("[hibernate] restored ({reason:?}) in {:?}", started.elapsed());
    }
}

/// Request a transition. Returns immediately; the work happens on a worker thread.
pub fn dispatch(app: &AppHandle, action: Action) {
    let app = app.clone();
    std::thread::spawn(move || app.state::<Hibernation>().run(&app, action));
}
