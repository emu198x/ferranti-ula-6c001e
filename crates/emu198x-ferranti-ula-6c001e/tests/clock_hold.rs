//! Drive Z80 machine cycles through the gate-level model and through
//! [`FerrantiUla`], and check the waits against numbers worked out by hand.
//!
//! The rule is Chris Smith's *The ZX Spectrum ULA*, chapter 18, Figure 18-15.
//! While C2 or C3 is high, 12 of every 16 counts, the ULA can hold the CPU
//! clock high. That is six T-states in every eight (p. 192).
//!
//! # Arrivals
//!
//! A count of the master counter lasts half a T-state. The CPU clock rises on
//! odd counts and falls on even ones. A T-state that rises at count 3 would fall
//! at count 4, just as C2 goes high, so it is held until count 16: 12 counts, or
//! 6 T-states. Each later arrival waits one T-state less. The tests number the
//! arrivals from that one:
//!
//! | Arrival | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
//! |---|---|---|---|---|---|---|---|---|
//! | T1 rises at count | 3 | 5 | 7 | 9 | 11 | 13 | 15 | 17 |
//! | Waits, in T-states | 6 | 5 | 4 | 3 | 2 | 1 | 0 | 0 |
//!
//! A T-state that has waited falls at count 16, so the next one is arrival 7.
//!
//! # Alignment
//!
//! Every sweep starts in the fifth 16-count cycle of display line 100. Arrival
//! `n` has the rising edge of T1 at count `64 + 3 + 2n` of that line.

use emu198x_bus_sinclair_zx_spectrum::timing::{SCREEN_HEIGHT, SCREEN_WIDTH};
use emu198x_bus_sinclair_zx_spectrum::{MemoryBus, Ula};
use emu198x_ferranti_ula_6c001e::hdl_model::{HC_PER_LINE, HdlGate, Pins};
use emu198x_ferranti_ula_6c001e::{FerrantiUla, UlaRevision};

/// The display line and count that the sweeps are aligned to.
const LINE: u16 = 100;
const CYCLE_START: u16 = 64;

const LINES_PER_FRAME: u16 = 312;
const DISPLAY_LINES: u16 = 192;
const DISPLAY_COUNTS: u16 = 256;
const INT_LINE: u16 = 248;

const TICKS_PER_FRAME: u32 = HC_PER_LINE as u32 * LINES_PER_FRAME as u32;

/// Waits in T1 for arrivals 0 to 7.
const WAITS: [u32; 8] = [6, 5, 4, 3, 2, 1, 0, 0];

/// The pins after the rising edge and after the falling edge of one T-state.
type TState = [Pins; 2];

fn idle(a: u16) -> Pins {
    Pins {
        a,
        mreq_n: true,
        iorq_n: true,
    }
}

fn mreq(a: u16) -> Pins {
    Pins {
        mreq_n: false,
        ..idle(a)
    }
}

fn iorq(a: u16) -> Pins {
    Pins {
        iorq_n: false,
        ..idle(a)
    }
}

/// A three T-state read. /MREQ falls halfway through T1 and rises halfway
/// through T3.
fn memory_read(a: u16) -> Vec<TState> {
    vec![[idle(a), mreq(a)], [mreq(a), mreq(a)], [mreq(a), idle(a)]]
}

/// A four T-state opcode fetch. /MREQ rises with the start of T3, when the
/// refresh address appears. It is low again from halfway through T3 to halfway
/// through T4, for the refresh.
fn opcode_fetch(a: u16, refresh: u16) -> Vec<TState> {
    vec![
        [idle(a), mreq(a)],
        [mreq(a), mreq(a)],
        [idle(refresh), mreq(refresh)],
        [mreq(refresh), idle(refresh)],
    ]
}

/// A port access: T1, T2, the automatic wait state Tw, and T3.
///
/// /IORQ falls just after the rising edge that starts T2, and rises just after
/// the falling edge in T3. So the ULA first sees it while the clock is high in
/// T2, in time to hold that T-state, and first latches it on the rising edge
/// that starts Tw.
fn port_access(a: u16) -> Vec<TState> {
    vec![
        [idle(a), idle(a)],
        [iorq(a), iorq(a)],
        [iorq(a), iorq(a)],
        [iorq(a), idle(a)],
    ]
}

/// The 48K's memory: `$4000` to `$7FFF` shares its bus with the ULA.
struct Memory48K;

impl MemoryBus for Memory48K {
    fn read(&self, _addr: u16) -> u8 {
        0
    }

    fn write(&mut self, _addr: u16, _value: u8) {}

    fn is_contended(&self, addr: u16) -> bool {
        (0x4000..0x8000).contains(&addr)
    }
}

/// Something that makes the CPU clock from the 7 MHz clock.
trait ClockSource: Clone {
    /// Line and count of the edge that the next [`Self::tick`] may make.
    fn position(&self) -> (u16, u16);

    /// Runs one 7 MHz period with these pins. True if the CPU clock moved.
    fn tick(&mut self, pins: Pins) -> bool;
}

/// The gate-level model, with a line counter to give it /Border.
#[derive(Clone)]
struct Model {
    gate: HdlGate,
    line: u16,
}

impl Model {
    fn new() -> Self {
        // The clock rises on odd counts.
        Self {
            gate: HdlGate::new(1),
            line: 0,
        }
    }
}

impl ClockSource for Model {
    fn position(&self) -> (u16, u16) {
        (self.line, self.gate.hc)
    }

    fn tick(&mut self, pins: Pins) -> bool {
        let border_n = self.line < DISPLAY_LINES && self.gate.hc < DISPLAY_COUNTS;
        let moved = self.gate.clk7_edge(pins, border_n);
        if self.gate.hc == 0 {
            self.line = (self.line + 1) % LINES_PER_FRAME;
        }
        moved
    }
}

#[derive(Clone)]
struct Chip {
    ula: FerrantiUla,
    framebuffer: Vec<u8>,
}

impl Chip {
    fn new() -> Self {
        Self {
            ula: FerrantiUla::new(UlaRevision::Ferranti6C),
            framebuffer: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
        }
    }
}

impl ClockSource for Chip {
    /// The tick at pixel `p` makes the edge that belongs to count `p + 1`.
    fn position(&self) -> (u16, u16) {
        let (scan, pixel, ..) = self.ula.debug_raster();
        if pixel + 1 == HC_PER_LINE {
            ((scan + 1) % LINES_PER_FRAME, 0)
        } else {
            (scan, pixel + 1)
        }
    }

    fn tick(&mut self, pins: Pins) -> bool {
        self.ula.tick(
            &Memory48K,
            pins.a,
            !pins.mreq_n,
            !pins.iorq_n,
            false,
            &mut self.framebuffer,
        );
        self.ula.cpu_clock_active()
    }
}

/// Runs the clock with an uncontended address on the bus until the next edge is
/// at `line` and `count`. Both sources start with a rising edge at count 1, so
/// an odd count is a rising edge.
fn run_to(source: &mut impl ClockSource, line: u16, count: u16) {
    for _ in 0..TICKS_PER_FRAME {
        if source.position() == (line, count) {
            return;
        }
        assert!(source.tick(idle(0)), "nothing here should be held");
    }
    panic!("line {line}, count {count} was never reached");
}

/// Runs machine cycles from a rising edge. Returns the waits in each T-state.
/// The pins only change when the CPU clock does.
fn waits(source: &mut impl ClockSource, t_states: &[TState]) -> Vec<u32> {
    let mut pins = idle(0);
    t_states
        .iter()
        .map(|&[after_rise, after_fall]| {
            assert!(source.tick(pins), "a low clock is never held");
            pins = after_rise;

            let mut held = 0;
            while !source.tick(pins) {
                held += 1;
                assert!(held < 32, "the clock was never released");
            }
            pins = after_fall;

            assert_eq!(held % 2, 0, "waits are whole T-states");
            held / 2
        })
        .collect()
}

/// Checks all eight arrivals on the model and then on the chip.
fn check(name: &str, t_states: &[TState], expected: [&[u32]; 8]) {
    let mut model = Model::new();
    let mut chip = Chip::new();
    for (arrival, expected) in (0..).zip(expected) {
        let count = CYCLE_START + 3 + 2 * arrival;

        run_to(&mut model, LINE, count);
        let actual = waits(&mut model.clone(), t_states);
        assert_eq!(actual, expected, "model, {name}, arrival {arrival}");

        run_to(&mut chip, LINE, count);
        let actual = waits(&mut chip.clone(), t_states);
        assert_eq!(actual, expected, "chip, {name}, arrival {arrival}");
    }
}

#[test]
fn a_contended_memory_read_waits_in_t1() {
    check(
        "read",
        &memory_read(0x4000),
        [
            &[6, 0, 0],
            &[5, 0, 0],
            &[4, 0, 0],
            &[3, 0, 0],
            &[2, 0, 0],
            &[1, 0, 0],
            &[0, 0, 0],
            &[0, 0, 0],
        ],
    );
}

/// The refresh never waits, even with a contended address. The request latched
/// at the start of T3 covers T3, and the refresh's own request covers T4.
#[test]
fn a_contended_opcode_fetch_waits_in_t1_and_not_for_its_refresh() {
    for refresh in [0x3F00, 0x7F00] {
        check(
            "fetch",
            &opcode_fetch(0x4000, refresh),
            [
                &[6, 0, 0, 0],
                &[5, 0, 0, 0],
                &[4, 0, 0, 0],
                &[3, 0, 0, 0],
                &[2, 0, 0, 0],
                &[1, 0, 0, 0],
                &[0, 0, 0, 0],
                &[0, 0, 0, 0],
            ],
        );
    }
}

#[test]
fn an_uncontended_access_never_waits() {
    check("read", &memory_read(0x8000), [&[0; 3]; 8]);
    check("fetch", &opcode_fetch(0x8000, 0x3F00), [&[0; 4]; 8]);
}

/// A finished access must not cancel the wait of the next one.
///
/// Two reads, 3 T-states each. When the first waits, or is arrival 6, its T1
/// falls at count 16. Its T2 and T3 rise at 17 and 19, so the second read rises
/// at 21, which is arrival 1 and waits 5. After arrival 7 it waits 4.
///
/// Two fetches, 4 T-states each, start one T-state later than that: 4 and 3.
#[test]
fn back_to_back_accesses_each_wait() {
    let reads = [memory_read(0x4000), memory_read(0x4001)].concat();
    check(
        "two reads",
        &reads,
        [
            &[6, 0, 0, 5, 0, 0],
            &[5, 0, 0, 5, 0, 0],
            &[4, 0, 0, 5, 0, 0],
            &[3, 0, 0, 5, 0, 0],
            &[2, 0, 0, 5, 0, 0],
            &[1, 0, 0, 5, 0, 0],
            &[0, 0, 0, 5, 0, 0],
            &[0, 0, 0, 4, 0, 0],
        ],
    );

    let fetches = [opcode_fetch(0x4000, 0x3F00), opcode_fetch(0x4001, 0x3F01)].concat();
    check(
        "two fetches",
        &fetches,
        [
            &[6, 0, 0, 0, 4, 0, 0, 0],
            &[5, 0, 0, 0, 4, 0, 0, 0],
            &[4, 0, 0, 0, 4, 0, 0, 0],
            &[3, 0, 0, 0, 4, 0, 0, 0],
            &[2, 0, 0, 0, 4, 0, 0, 0],
            &[1, 0, 0, 0, 4, 0, 0, 0],
            &[0, 0, 0, 0, 4, 0, 0, 0],
            &[0, 0, 0, 0, 3, 0, 0, 0],
        ],
    );
}

/// Only the port request holds the clock, in T2. T2 is one arrival after T1.
#[test]
fn an_even_port_at_an_uncontended_address_waits_in_t2() {
    for port in [0x00FE, 0x80FE, 0xC0FE] {
        check(
            "even port, uncontended",
            &port_access(port),
            [
                &[0, 5, 0, 0],
                &[0, 4, 0, 0],
                &[0, 3, 0, 0],
                &[0, 2, 0, 0],
                &[0, 1, 0, 0],
                &[0, 0, 0, 0],
                &[0, 0, 0, 0],
                &[0, 6, 0, 0],
            ],
        );
    }
}

/// The address holds T1. After a wait there, or for arrival 6, T2 is arrival 7
/// and runs on. After arrival 7, T2 is arrival 0 of the next cycle.
#[test]
fn an_even_port_at_a_contended_address_waits_in_t1_then_t2() {
    check(
        "even port, contended",
        &port_access(0x40FE),
        [
            &[6, 0, 0, 0],
            &[5, 0, 0, 0],
            &[4, 0, 0, 0],
            &[3, 0, 0, 0],
            &[2, 0, 0, 0],
            &[1, 0, 0, 0],
            &[0, 0, 0, 0],
            &[0, 6, 0, 0],
        ],
    );
}

/// The address alone holds the clock and no request is ever latched, so every
/// T-state is a new arrival. After a wait come arrival 7 (none), arrival 0 (6)
/// and arrival 7 again (none).
#[test]
fn an_odd_port_at_a_contended_address_can_wait_in_every_t_state() {
    check(
        "odd port, contended",
        &port_access(0x40FF),
        [
            &[6, 0, 6, 0],
            &[5, 0, 6, 0],
            &[4, 0, 6, 0],
            &[3, 0, 6, 0],
            &[2, 0, 6, 0],
            &[1, 0, 6, 0],
            &[0, 0, 6, 0],
            &[0, 6, 0, 6],
        ],
    );
}

#[test]
fn an_odd_port_at_an_uncontended_address_never_waits() {
    for port in [0x00FF, 0x80FF, 0xC0FF] {
        check("odd port, uncontended", &port_access(port), [&[0; 4]; 8]);
    }
}

/// The sweeps above sit inside a line. This one covers every arrival around both
/// ends of the display part, where the wait must start and stop cleanly.
#[test]
fn reads_wait_only_in_the_display_part_of_a_line() {
    for count in (1..HC_PER_LINE).step_by(2) {
        // T1's falling edge is the one that can be held.
        let expected = if count + 1 < DISPLAY_COUNTS && count >= 3 {
            WAITS[usize::from((count - 3) % 16 / 2)]
        } else {
            0
        };
        for (line, expected) in [(DISPLAY_LINES - 1, expected), (DISPLAY_LINES, 0)] {
            let mut model = Model::new();
            model.line = line;
            run_to(&mut model, line, count);
            let actual = waits(&mut model, &memory_read(0x4000));
            assert_eq!(actual, [expected, 0, 0], "model, {line}:{count}");
        }
    }

    let mut chip = Chip::new();
    for line in [DISPLAY_LINES - 1, DISPLAY_LINES] {
        for count in (1..HC_PER_LINE).step_by(2) {
            let mut model = Model::new();
            model.line = line;
            run_to(&mut model, line, count);

            run_to(&mut chip, line, count);
            assert_eq!(
                waits(&mut chip.clone(), &memory_read(0x4000)),
                waits(&mut model, &memory_read(0x4000)),
                "{line}:{count}"
            );
        }
    }
}

/// The 48K raises INT at line 248, count 0. The display starts 64 lines later,
/// at line 312: 64 x 224 = 14336 T-states. C2 first goes high 4 counts, or 2
/// T-states, into the line, so a waiting CPU is first held at 14338.
#[test]
fn the_display_and_the_first_wait_follow_the_interrupt() {
    const LINE_TSTATES: u32 = 224;
    const DISPLAY: u32 = (LINES_PER_FRAME - INT_LINE) as u32 * LINE_TSTATES;
    assert_eq!(DISPLAY, 14_336);

    fn first_wait(source: &mut impl ClockSource) -> u32 {
        run_to(source, INT_LINE - 1, HC_PER_LINE - 1);
        assert!(source.tick(idle(0)));
        assert_eq!(source.position(), (INT_LINE, 0));
        let mut ticks = 0;
        while source.tick(idle(0x4000)) {
            ticks += 1;
            assert!(ticks < TICKS_PER_FRAME, "the clock was never held");
        }
        ticks
    }

    assert_eq!(first_wait(&mut Model::new()), 2 * (DISPLAY + 2));
    assert_eq!(first_wait(&mut Chip::new()), 2 * (DISPLAY + 2));

    // The chip's own INT output, measured to the same place in line 0.
    let mut chip = Chip::new();
    while !chip.ula.interrupt_active() {
        chip.tick(idle(0));
    }
    let (line, count) = chip.position();
    assert_eq!(line, INT_LINE);
    let mut ticks = 0;
    while chip.position() != (0, count) {
        chip.tick(idle(0));
        ticks += 1;
    }
    assert_eq!(ticks, 2 * DISPLAY);
}
