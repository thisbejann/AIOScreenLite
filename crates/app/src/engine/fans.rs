//! The fan LCDs: which are connected, on which port, and a player for each.
//!
//! A fan LCD tells its uid only once its port is open, and only one program
//! can have it open. So one thread does all the opening and hands each LCD to
//! the player of its uid, and players never look for ports themselves. No
//! port is opened unless a `[[lcd]]` table waits for its LCD.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aioscreen_lcd::{lcd_ports, DeviceInfo, Lcd, LcdError, LcdKind, SerialTransport, Transport};
use aioscreen_player::{PlaybackState, Reload, SettingsFile};

use super::{run, Command, Pc, Shared, Status};

/// The settings file is looked at, and a missing LCD looked for, this often.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// A port that would not open or answer is tried again after this.
const RETRY: Duration = Duration::from_secs(2);
/// One another program holds is left alone longer: opening it as soon as
/// that program lets go for a moment would be fighting over it.
const RETRY_HELD: Duration = Duration::from_secs(10);

/// The ports fan LCDs may be on. Each call may be made on any thread.
pub trait FanPorts<T: Transport>: Send + Sync + 'static {
    /// Their names, without opening any.
    fn list(&self) -> Vec<String>;
    /// Opens one and asks the LCD what it is.
    fn open(&self, port: &str) -> Result<Lcd<T>, LcdError>;
}

/// The PC's serial ports.
pub struct SerialFans {
    /// A port the user gave the AIO LCD's player.
    pub taken: Option<String>,
}

impl FanPorts<SerialTransport> for SerialFans {
    fn list(&self) -> Vec<String> {
        let free = |name: &String| {
            let taken = self.taken.as_deref();
            !taken.is_some_and(|taken| taken.eq_ignore_ascii_case(name))
        };
        lcd_ports()
            .unwrap_or_default()
            .into_iter()
            .filter(|port| port.kind == LcdKind::Fan)
            .map(|port| port.name)
            .filter(free)
            .collect()
    }

    fn open(&self, port: &str) -> Result<Lcd<SerialTransport>, LcdError> {
        Lcd::connect(SerialTransport::open(Some(port))?)
    }
}

/// A fan LCD the settings have a table for, and what its player is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct FanStatus {
    pub uid: String,
    pub connected: bool,
    pub state: Option<PlaybackState>,
    pub reason: String,
    pub theme_id: String,
    pub theme_label: String,
    /// What it waits for, or a Theme that would not load.
    pub note: Option<String>,
    /// Known once it has been connected.
    pub device: Option<DeviceInfo>,
}

/// One `[[lcd]]` table's fan LCD.
#[derive(Clone)]
struct Slot {
    uid: String,
    /// Its player's.
    status: Arc<Mutex<Status>>,
    /// Why there is no LCD to play on yet.
    waiting: Option<String>,
}

impl Slot {
    fn status(&self) -> FanStatus {
        let status = self.status.lock().unwrap().clone();
        FanStatus {
            uid: self.uid.clone(),
            connected: status.connected,
            state: status.state,
            reason: status.reason,
            theme_id: status.theme_id,
            theme_label: status.theme_label,
            note: if status.connected {
                status.note
            } else {
                self.waiting.clone()
            },
            device: status.device,
        }
    }
}

enum Event<T: Transport> {
    /// The settings were saved: look at them now.
    Saved,
    /// The LCD of this uid is lost, and its port closed.
    Lost(String),
    /// What opening a port gave.
    Opened(String, Result<Lcd<T>, LcdError>),
    Quit,
}

/// The engine's hold on the fans' thread.
pub(super) struct Fans {
    tell: Box<dyn Fn(&Command) + Send>,
    slots: Arc<Mutex<Vec<Slot>>>,
    thread: JoinHandle<()>,
}

impl Fans {
    /// `aio` is the AIO LCD's status, whose table is not a fan's.
    pub(super) fn start<T: Transport + Send + 'static>(
        ports: Arc<dyn FanPorts<T>>,
        pc: Arc<Pc>,
        aio: Arc<Mutex<Status>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let slots = Arc::new(Mutex::new(Vec::new()));
        let finder = Finder {
            settings: SettingsFile::new(&pc.options.settings_path),
            tables: Vec::new(),
            ports,
            pc,
            aio,
            tx: tx.clone(),
            slots: Arc::clone(&slots),
            players: HashMap::new(),
            seen: HashMap::new(),
        };
        let thread = std::thread::Builder::new()
            .name("fans".into())
            .spawn(move || finder.run(&rx))
            .expect("spawn the fans' thread");
        let tell = Box::new(move |command: &Command| {
            let event = match command {
                Command::SettingsSaved => Event::Saved,
                Command::Quit => Event::Quit,
                // Pause is shared, and the Edit Preview is the AIO LCD's.
                Command::Hold(_) | Command::Preview(_) | Command::EndPreview => return,
            };
            let _ = tx.send(event);
        });
        Self {
            tell,
            slots,
            thread,
        }
    }

    pub(super) fn send(&self, command: &Command) {
        (self.tell)(command);
    }

    pub(super) fn status(&self) -> Vec<FanStatus> {
        self.slots
            .lock()
            .unwrap()
            .iter()
            .map(Slot::status)
            .collect()
    }

    /// Ends, after a Quit, once every fan is off.
    pub(super) fn into_thread(self) -> JoinHandle<()> {
        self.thread
    }
}

/// What is known of a listed port. One not known is opened when an LCD is
/// missing.
enum Seen {
    Opening,
    /// It failed, and why; not tried before then.
    Refused(Instant, String),
    /// The LCD with this uid is there, and no player has it.
    Idle(String),
    /// A player has it.
    Played,
}

/// A fan LCD's player thread.
struct Playing<T: Transport> {
    port: String,
    /// Its LCD is gone; `lcds` takes the next.
    lost: bool,
    lcds: Sender<Lcd<T>>,
    commands: Sender<Command>,
    thread: JoinHandle<()>,
}

struct Finder<T: Transport> {
    settings: SettingsFile,
    /// The uids of the last good settings, the AIO LCD's included.
    tables: Vec<String>,
    ports: Arc<dyn FanPorts<T>>,
    pc: Arc<Pc>,
    aio: Arc<Mutex<Status>>,
    tx: Sender<Event<T>>,
    slots: Arc<Mutex<Vec<Slot>>>,
    /// By uid. One whose table is gone stays until its thread has ended.
    players: HashMap<String, Playing<T>>,
    seen: HashMap<String, Seen>,
}

impl<T: Transport + Send + 'static> Finder<T> {
    fn run(mut self, events: &Receiver<Event<T>>) {
        loop {
            self.follow_settings();
            self.reap();
            self.look();
            match events.recv_timeout(LOOK_EVERY) {
                Ok(Event::Saved) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Event::Lost(uid)) => self.lost(&uid),
                Ok(Event::Opened(port, result)) => self.opened(port, result),
                Ok(Event::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        for player in self.players.values() {
            let _ = player.commands.send(Command::Quit);
        }
        self.pc.wake();
        for (_, player) in self.players {
            let _ = player.thread.join();
        }
    }

    /// Gives each table a slot, and ends the player of one that is gone.
    fn follow_settings(&mut self) {
        if let Reload::Loaded(settings) = self.settings.poll() {
            self.tables = settings.lcds.into_iter().map(|lcd| lcd.uid).collect();
        }
        let aio = self
            .aio
            .lock()
            .unwrap()
            .device
            .as_ref()
            .map(|d| d.uid.clone());
        let wanted = || self.tables.iter().filter(|uid| Some(*uid) != aio.as_ref());
        let mut slots = self.slots.lock().unwrap();
        if wanted().eq(slots.iter().map(|slot| &slot.uid)) {
            return;
        }
        let old = std::mem::take(&mut *slots);
        *slots = wanted()
            .map(|uid| {
                let kept = old.iter().find(|slot| slot.uid == *uid);
                kept.cloned().unwrap_or_else(|| Slot {
                    uid: uid.clone(),
                    status: Arc::default(),
                    waiting: None,
                })
            })
            .collect();
        for (uid, player) in &self.players {
            if !slots.iter().any(|slot| slot.uid == *uid) {
                let _ = player.commands.send(Command::Quit);
            }
        }
        drop(slots);
        self.pc.wake();
        (self.pc.changed)();
    }

    /// Forgets players that have ended. Their ports are free again.
    fn reap(&mut self) {
        let seen = &mut self.seen;
        self.players.retain(|uid, player| {
            let ended = player.thread.is_finished();
            if ended && !player.lost {
                seen.insert(player.port.clone(), Seen::Idle(uid.clone()));
            }
            !ended
        });
    }

    /// The uids with a table and no LCD.
    fn missing(&self) -> Vec<String> {
        let slots = self.slots.lock().unwrap();
        let uids = slots.iter().map(|slot| slot.uid.clone());
        uids.filter(|uid| self.players.get(uid).is_none_or(|p| p.lost))
            .collect()
    }

    /// Opens the ports a missing LCD may be on. The AIO LCD comes first: until
    /// it is found, or known to be hard to find, a table may be its own.
    fn look(&mut self) {
        let missing = self.missing();
        let aio_settled = {
            let aio = self.aio.lock().unwrap();
            aio.device.is_some() || aio.note.is_some()
        };
        if missing.is_empty() || !aio_settled {
            return;
        }
        let listed = self.ports.list();
        self.seen.retain(|port, seen| {
            matches!(seen, Seen::Opening | Seen::Played) || listed.contains(port)
        });
        for port in listed {
            let open = match self.seen.get(&port) {
                None => true,
                Some(Seen::Refused(until, _)) => Instant::now() >= *until,
                Some(Seen::Idle(uid)) => missing.contains(uid),
                Some(Seen::Opening | Seen::Played) => false,
            };
            if open {
                self.open(port);
            }
        }
        self.say_waiting(&missing);
    }

    /// Opens `port` on a thread of its own: one that hangs holds up nothing.
    fn open(&mut self, port: String) {
        self.seen.insert(port.clone(), Seen::Opening);
        let (ports, tx) = (Arc::clone(&self.ports), self.tx.clone());
        std::thread::Builder::new()
            .name("fan-port".into())
            .spawn(move || {
                let result = ports.open(&port);
                let _ = tx.send(Event::Opened(port, result));
            })
            .expect("spawn a port's thread");
    }

    fn opened(&mut self, port: String, result: Result<Lcd<T>, LcdError>) {
        let seen = match result {
            Ok(lcd) => {
                let uid = lcd.info().uid.clone();
                if self.missing().contains(&uid) {
                    self.play(uid, port.clone(), lcd);
                    Seen::Played
                } else {
                    Seen::Idle(uid)
                }
            }
            Err(LcdError::PortBusy(_)) => Seen::Refused(
                Instant::now() + RETRY_HELD,
                format!("{port} is in use by another program"),
            ),
            Err(why) => Seen::Refused(Instant::now() + RETRY, format!("{port}: {why}")),
        };
        self.seen.insert(port, seen);
    }

    /// Hands `lcd` to the player of its uid, which is started if need be.
    fn play(&mut self, uid: String, port: String, lcd: Lcd<T>) {
        if let Some(player) = self.players.get_mut(&uid) {
            player.port = port;
            player.lost = false;
            let _ = player.lcds.send(lcd);
            return;
        }
        let slots = self.slots.lock().unwrap();
        let slot = slots.iter().find(|slot| slot.uid == uid);
        let status = Arc::clone(&slot.expect("a missing LCD has a slot").status);
        drop(slots);
        let shared = Shared {
            kind: LcdKind::Fan,
            pc: Arc::clone(&self.pc),
            status,
        };
        let (lcds, inbox) = mpsc::channel();
        let (commands, rx) = mpsc::channel();
        let _ = lcds.send(lcd);
        let (tx, lost) = (self.tx.clone(), uid.clone());
        // Told once per loss, so it never undoes the LCD that answers it.
        let mut told = false;
        let connect = move || match inbox.try_recv() {
            Ok(lcd) => {
                told = false;
                Ok(lcd)
            }
            Err(_) => {
                if !std::mem::replace(&mut told, true) {
                    let _ = tx.send(Event::Lost(lost.clone()));
                }
                Err(LcdError::NotFound)
            }
        };
        let thread = std::thread::Builder::new()
            .name("fan-player".into())
            .spawn(move || run(connect, rx, shared))
            .expect("spawn a fan's player thread");
        let player = Playing {
            port,
            lost: false,
            lcds,
            commands,
            thread,
        };
        self.players.insert(uid, player);
    }

    /// The LCD may come back on any port, and others may have moved too.
    fn lost(&mut self, uid: &str) {
        if let Some(player) = self.players.get_mut(uid) {
            player.lost = true;
            self.seen.remove(&player.port);
        }
        self.seen.retain(|_, seen| !matches!(seen, Seen::Idle(_)));
    }

    fn say_waiting(&self, missing: &[String]) {
        let refused = self.seen.values().find_map(|seen| match seen {
            Seen::Refused(_, why) => Some(format!("Waiting for this fan LCD: {why}")),
            _ => None,
        });
        let why = refused.unwrap_or_else(|| "This fan LCD is not connected".to_owned());
        let mut changed = false;
        for slot in self.slots.lock().unwrap().iter_mut() {
            if missing.contains(&slot.uid) && slot.waiting.as_ref() != Some(&why) {
                slot.waiting = Some(why.clone());
                changed = true;
            }
        }
        if changed {
            (self.pc.changed)();
        }
    }
}
