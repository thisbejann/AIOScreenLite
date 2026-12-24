//! Integration tests for live sensors: the real readers on fake hardware
//! ports (PawnIO's SMN and MSR registers, ADLX, the Windows CPU and memory counters),
//! through the player core seam into frames on a fake LCD.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_player::fake::FakeClock;
use aioscreen_player::{
    load_scene, Clock, CpuLoad, CpuPower, CpuTemperature, CpuTimes, GpuMetrics, GpuSample,
    GpuSensors, LiveSensors, LocalTime, Memory, MemoryStatus, MsrPort, Player, SensorHub,
    SensorSource, SmnPort, SystemPort, MSR_PKG_ENERGY_STAT, MSR_PWR_UNIT, THM_TCON_CUR_TMP,
};
use common::*;

/// Values handed out one per call; the last one repeats.
#[derive(Clone)]
struct Script<T: Clone>(Rc<RefCell<VecDeque<T>>>);

impl<T: Clone> Script<T> {
    fn new(items: impl IntoIterator<Item = T>) -> Self {
        Self(Rc::new(RefCell::new(items.into_iter().collect())))
    }

    fn next(&self) -> T {
        let mut queue = self.0.borrow_mut();
        if queue.len() > 1 {
            queue.pop_front().unwrap()
        } else {
            queue.front().cloned().unwrap()
        }
    }
}

/// An SMN register that reads the scripted raw words, and records the
/// addresses asked for.
struct FakeSmn {
    raw: Script<Option<u32>>,
    asked: Rc<RefCell<Vec<u32>>>,
}

impl SmnPort for FakeSmn {
    fn read_smn(&mut self, address: u32) -> Option<u32> {
        self.asked.borrow_mut().push(address);
        self.raw.next()
    }
}

/// RAPL registers: the energy count per sample, in units of 2^-16 J.
struct FakeMsr(Script<Option<u32>>);

impl MsrPort for FakeMsr {
    fn read_msr(&mut self, register: u32) -> Option<u64> {
        match register {
            MSR_PWR_UNIT => Some(0x000A_1003),
            MSR_PKG_ENERGY_STAT => self.0.next().map(u64::from),
            _ => panic!("{register:#x} is not a power register"),
        }
    }
}

/// The CPU power after each sample. `samples` holds, for the baseline and
/// then each sample, the second it is taken at and the energy count.
fn watts(samples: &[(u64, Option<u32>)]) -> Vec<Option<f64>> {
    let counts = Script::new(samples.iter().map(|s| s.1));
    // The clock is asked only after a count was read.
    let times = Script::new(
        samples
            .iter()
            .filter(|s| s.1.is_some())
            .map(|s| Duration::from_secs(s.0)),
    );
    let power = CpuPower::new(FakeMsr(counts), move || times.next());
    let mut sensors = LiveSensors::from_readers(vec![Box::new(power)]);
    samples[1..]
        .iter()
        .map(|_| {
            sensors.refresh();
            sensors.read("cpuLayout_powerDraw")
        })
        .collect()
}

/// `joules` as an energy count.
fn energy(joules: u32) -> Option<u32> {
    Some(joules << 16)
}

struct FakeGpu(Script<Option<GpuSample>>);

impl GpuMetrics for FakeGpu {
    fn sample(&mut self) -> Option<GpuSample> {
        self.0.next()
    }
}

struct FakeSystem {
    times: Script<Option<CpuTimes>>,
    memory: Option<MemoryStatus>,
}

impl SystemPort for FakeSystem {
    fn cpu_times(&mut self) -> Option<CpuTimes> {
        self.times.next()
    }

    fn memory(&mut self) -> Option<MemoryStatus> {
        self.memory
    }
}

/// The register word for `celsius` (a multiple of 0.125) without the range flag.
fn register(celsius: f64) -> u32 {
    ((celsius / 0.125) as u32) << 21
}

fn times(idle: u64, kernel: u64, user: u64) -> Option<CpuTimes> {
    Some(CpuTimes { idle, kernel, user })
}

struct Rig {
    sensors: LiveSensors,
    asked: Rc<RefCell<Vec<u32>>>,
}

/// Every reader on scripted hardware: CPU temperature per second from `raw`.
fn rig(raw: Vec<Option<u32>>, gpu: Option<GpuSample>) -> Rig {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let smn = FakeSmn {
        raw: Script::new(raw),
        asked: Rc::clone(&asked),
    };
    // 25% busy every second: 100 ticks total, 75 of them idle.
    let system = || FakeSystem {
        times: Script::new((0..60).map(|s| times(75 * s, 100 * s, 0))),
        memory: Some(MemoryStatus {
            load: 42.0,
            total_bytes: 32 << 30,
            available_bytes: 16 << 30,
        }),
    };
    let sensors = LiveSensors::from_readers(vec![
        Box::new(CpuLoad::new(system())),
        Box::new(Memory::new(system())),
        Box::new(GpuSensors::new(FakeGpu(Script::new([gpu])))),
        Box::new(CpuTemperature::new(smn)),
    ]);
    Rig { sensors, asked }
}

fn gpu() -> GpuSample {
    GpuSample {
        usage: Some(12.0),
        temperature: Some(43.0),
        power: Some(40.0),
    }
}

fn clock() -> FakeClock {
    // 10:58:30, so five seconds stay inside one clock minute.
    FakeClock::starting_at(LocalTime::new(2026, 12, 11, 10, 58, 30))
}

fn player(sensors: impl SensorSource) -> Player<FakeTransport, impl SensorSource, FakeClock> {
    let theme = theme("WatchingUniverse");
    let lcd = connected_lcd();
    let backdrop = load_scene(&theme, &library(), lcd.info().canvas_size()).unwrap();
    Player::new(lcd, renderer(&theme), Box::new(backdrop), sensors, clock())
}

fn run_for(player: &mut Player<FakeTransport, impl SensorSource, FakeClock>, seconds: u64) {
    player
        .run(|c| c.monotonic() < Duration::from_secs(seconds))
        .unwrap();
}

fn texts(sensors: &mut LiveSensors) -> Vec<String> {
    let theme = theme("WatchingUniverse");
    sensors.refresh();
    texts_of(renderer(&theme).samples(&LocalTime::new(2026, 12, 11, 10, 58, 30), sensors))
}

#[test]
fn sensor_values_reach_frames_about_once_a_second() {
    // 40 °C for two seconds, 41 for two, then 42: three frames over five
    // seconds, because only a changed text is worth sending.
    let raw = [40.0, 40.0, 41.0, 41.0, 42.0].map(|c| Some(register(c)));
    let mut player = player(rig(raw.to_vec(), Some(gpu())).sensors);
    run_for(&mut player, 5);
    let (lcd, _) = player.into_parts();
    let sent = sent(&lcd.into_transport());
    assert_eq!(distinct_frames(&sent), 3, "{sent:?}");
}

#[test]
fn sensors_are_sampled_once_per_tick_however_many_widgets_use_them() {
    let Rig { sensors, asked } = rig(vec![Some(register(50.0))], Some(gpu()));
    let mut player = player(sensors);
    run_for(&mut player, 4);
    // WatchingUniverse has several CPU-temperature widgets; one register read
    // per tick serves them all, and it is the thermal register.
    assert_eq!(asked.borrow().len(), 4);
    assert!(asked.borrow().iter().all(|a| *a == THM_TCON_CUR_TMP));
}

#[test]
fn every_reading_is_drawn_in_its_widget() {
    let mut rig = rig(vec![Some(register(55.0))], Some(gpu()));
    // The first sample only sets the CPU-load baseline; the second has a delta.
    rig.sensors.refresh();
    let texts = texts(&mut rig.sensors);
    for expected in ["55°C", "25%", "43°C", "12%", "40", "42%", "16.0", "32"] {
        assert!(
            texts.iter().any(|t| t == expected),
            "{expected} missing from {texts:?}"
        );
    }
}

#[test]
fn missing_sensors_render_dashes_and_nothing_crashes() {
    // No PawnIO (the register cannot be read), no AMD GPU, no memory status.
    let asked = Rc::new(RefCell::new(Vec::new()));
    let mut sensors = LiveSensors::from_readers(vec![
        Box::new(CpuTemperature::new(FakeSmn {
            raw: Script::new([None]),
            asked,
        })),
        Box::new(GpuSensors::new(FakeGpu(Script::new([None])))),
        Box::new(Memory::new(FakeSystem {
            times: Script::new([None]),
            memory: None,
        })),
    ]);
    let before = texts(&mut sensors);
    assert!(before.iter().filter(|t| *t == "--").count() >= 6);
    let mut player = player(sensors);
    run_for(&mut player, 3);
    let (lcd, _) = player.into_parts();
    assert_eq!(distinct_frames(&sent(&lcd.into_transport())), 1);
}

#[test]
fn without_any_readers_every_sensor_widget_shows_dashes() {
    let mut sensors = LiveSensors::from_readers(Vec::new());
    let texts = texts(&mut sensors);
    assert!(texts.contains(&"--".to_owned()));
    assert!(!texts.iter().any(|t| t.contains("°C")), "{texts:?}");
}

#[test]
fn the_register_flag_and_a_floating_bus_are_handled() {
    // Bit 19 set: the range is shifted down by 49 degrees.
    let flagged = (u32::from(104u16) * 8) << 21 | 0x8_0000;
    let mut a = rig(vec![Some(flagged)], None);
    assert!(texts(&mut a.sensors).contains(&"55°C".to_owned()));
    // A bus that reads all ones is not a temperature.
    let mut b = rig(vec![Some(u32::MAX)], None);
    assert!(!texts(&mut b.sensors).iter().any(|t| t.contains("°C")));
}

#[test]
fn cpu_power_is_the_energy_used_over_the_time_it_took() {
    assert_eq!(
        watts(&[(0, energy(10)), (1, energy(75)), (3, energy(275))]),
        [Some(65.0), Some(100.0)]
    );
    // 2^-16 J a count: 50 J before the 32-bit counter wraps and 38 after.
    let near_the_end = Some(u32::MAX - (50 << 16) + 1);
    assert_eq!(watts(&[(0, near_the_end), (1, energy(38))]), [Some(88.0)]);
}

#[test]
fn cpu_power_that_cannot_be_known_is_left_out_and_comes_back() {
    // No baseline, then a failed read.
    assert_eq!(
        watts(&[
            (0, None),
            (1, energy(10)),
            (2, energy(60)),
            (3, None),
            (4, energy(160)),
        ]),
        [None, Some(50.0), None, Some(50.0)]
    );
    // Paused so long that the counter may have wrapped more than once.
    assert_eq!(
        watts(&[(0, energy(10)), (3600, energy(400)), (3601, energy(470))]),
        [None, Some(70.0)]
    );
    // The counter was reset, then stands still.
    assert_eq!(
        watts(&[(0, energy(9000)), (1, energy(5)), (2, energy(5))]),
        [None, None]
    );
}

#[test]
fn cpu_power_reaches_its_widget() {
    let power = CpuPower::new(FakeMsr(Script::new([energy(0), energy(88)])), {
        let times = Script::new([0, 1].map(Duration::from_secs));
        move || times.next()
    });
    let mut sensors = LiveSensors::from_readers(vec![Box::new(power)]);
    let texts = texts(&mut sensors);
    assert!(texts.iter().any(|t| t.starts_with("88")), "{texts:?}");
}

#[test]
fn a_sensor_that_comes_back_shows_its_value_again() {
    let raw = vec![None, Some(register(61.0))];
    let mut rig = rig(raw, None);
    assert!(!texts(&mut rig.sensors).iter().any(|t| t.contains("°C")));
    assert!(texts(&mut rig.sensors).contains(&"61°C".to_owned()));
}

/// The real Windows counters, on whatever PC runs the tests.
#[cfg(windows)]
#[test]
fn the_real_cpu_load_and_memory_readers_give_sane_values() {
    let mut sensors = LiveSensors::start();
    std::thread::sleep(Duration::from_millis(300));
    sensors.refresh();
    let load = sensors.read("cpuLayout_utilization").expect("cpu load");
    assert!((0.0..=100.0).contains(&load), "{load}");
    let used = sensors.read("memLayout_utilization").expect("memory use");
    assert!((1.0..=100.0).contains(&used), "{used}");
    let (total, in_use) = (
        sensors.read("memLayout_total").unwrap(),
        sensors.read("memLayout_used").unwrap(),
    );
    assert!(total >= in_use && in_use > 0.0, "{in_use} of {total} GB");
}

/// Live sensors started again after earlier ones ended, or while others
/// still run, as engines do, all read the GPU. On an AMD PC, restarting ADLX
/// in one process corrupted the heap (#43).
#[cfg(windows)]
#[test]
fn live_sensors_can_start_again_and_side_by_side() {
    let gpu = |sensors: &mut LiveSensors| {
        sensors.refresh();
        sensors.read("graphics_utilization").is_some()
    };
    let mut first = LiveSensors::start();
    let has_gpu = gpu(&mut first);
    let mut beside = LiveSensors::start();
    assert_eq!(
        gpu(&mut beside),
        has_gpu,
        "a second engine reads the GPU too"
    );
    drop((first, beside));
    for _ in 0..5 {
        let mut again = LiveSensors::start();
        assert_eq!(gpu(&mut again), has_gpu);
    }
}

/// Counts its samples, and gives the count as the reading.
struct Counting(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl aioscreen_player::Reader for Counting {
    fn sample(&mut self, out: &mut aioscreen_player::Readings) {
        let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        out.insert("cpuLayout_load", n as f64);
    }
}

#[test]
fn several_players_share_one_sample() {
    let taken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let reader = Counting(taken.clone());
    let hub = SensorHub::start(move || LiveSensors::from_readers(vec![Box::new(reader)]));
    let mut players = [hub.clone(), hub.clone(), hub.clone(), hub.clone()];
    for player in &mut players {
        player.refresh();
        assert_eq!(player.read("cpuLayout_load"), Some(1.0));
    }
    // A second later the first to ask gets a new sample, for all of them.
    std::thread::sleep(Duration::from_millis(1000));
    for player in &mut players {
        player.refresh();
        assert_eq!(player.read("cpuLayout_load"), Some(2.0));
    }
    assert_eq!(hub.readings().read("cpuLayout_load"), Some(2.0));
    assert_eq!(taken.load(std::sync::atomic::Ordering::SeqCst), 2);
}
