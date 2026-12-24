//! Gate-level model of the ZX Spectrum ULA's contention handler, as drawn for
//! the Issue 3 and later ULA (Ferranti 6C001).
//!
//! The source is chapter 18 of Chris Smith's *The ZX Spectrum ULA*. The circuit
//! is Figure 18-15 (p. 206). Page numbers here are the printed ones.
//!
//! The figure is all NOR gates and inverters. In the names of the figure:
//!
//! ```text
//! CLKWAIT  = NOR(C2, C3)                           low while a wait is possible
//! A14 gate = NOR(A14, IOREQ)
//! A15 gate = NOR(IOREQ, /A15)
//! cancel   = NOT NOR(Border, IOREQTW3, MREQT23, /CPUCLK)
//! memory   = NOR(A14 gate, A15 gate, cancel, CLKWAIT)
//! io       = NOR(CLKWAIT, Border, /CPUCLK, /IOREQ, IOREQTW3)
//! CPUCLK   = C0 or memory or io
//! ```
//!
//! Both latches take their inputs from the Z80 pins and are clocked by CPUCLK.
//! No delay table is used: the waits come out of these gates.
//!
//! This is a reference for tests to compare against. It is not part of the
//! supported API and may change without notice.
//!
//! # Counter order
//!
//! `hc` is the count that applies to the next edge. [`HdlGate::clk7_edge`] works
//! out the gates with that count, moves the clock, then steps `hc`. C0 is bit 0
//! of the count and CPUCLK follows it, so in the real circuit the clock is low
//! when `hc` is odd (it is about to rise) and high when `hc` is even (it is about
//! to fall, or to be held).
//!
//! # What the book leaves open
//!
//! - **Latch type.** The text calls the latches "gated D transparent" (p. 197),
//!   but the figure puts an edge mark on their E inputs. A latch that is open for
//!   the whole time CPUCLK is high would pass /IOREQ straight through in port
//!   state T2, and the port would never wait. The text also says the /MREQ delay
//!   ends when the clock goes high (pp. 192-193). So this model samples on the
//!   rising edge.
//! - **Gate delays.** The `D` on the input names means "delayed", but the figure
//!   gives no times. Every gate here settles within one 7 MHz period.
//! - **Output stage.** Pages 196-197 describe more inversions between this
//!   circuit and the pin. `cpu_clk` is the CPU clock as Figure 18-3 (p. 191)
//!   draws it: in phase with C0, and held high by a wait.
//! - **Power-on state.** The book gives none. The constructors start both latches
//!   with no request latched.
//! - **Position in the line.** The chapter doesn't say where the border starts in
//!   counter terms, so the caller supplies `border_n`.

/// 7 MHz periods in one scan line.
pub const HC_PER_LINE: u16 = 448;

/// The Z80 pins the circuit looks at. Names ending in `_n` are active low.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pins {
    /// Address bus. The circuit uses A15, A14 and A0.
    pub a: u16,
    /// /MREQ: false during a memory request.
    pub mreq_n: bool,
    /// /IORQ: false during a port request.
    pub iorq_n: bool,
}

impl Pins {
    /// /IOREQ, the ULA port request: A0 OR /IORQ (p. 196, item 5).
    fn ioreq_n(self) -> bool {
        self.a & 0x0001 != 0 || self.iorq_n
    }
}

/// The contention handler: counter, CPU clock and the two request latches.
///
/// **Both latches are stored active low**, so `true` means no request was
/// latched. The book's IOREQTW3 and MREQT23 are the /Q outputs of the same
/// latches and are active high, which is the opposite.
#[derive(Clone, Copy, Debug)]
pub struct HdlGate {
    /// 7 MHz periods within the line, 0 to 447. Bits 0 to 3 are C0 to C3.
    ///
    /// This is the count for the edge the next [`Self::clk7_edge`] may make.
    pub hc: u16,
    /// Level of the clock sent to the Z80.
    pub cpu_clk: bool,
    /// /IOREQ as it was when the CPU clock last rose. Active low: the inverse of
    /// the book's IOREQTW3, which is high in port states Tw and T3 (p. 198).
    pub ioreqtw3: bool,
    /// /MREQ as it was when the CPU clock last rose. Active low: the inverse of
    /// the book's MREQT23, which is high in memory states T2 and T3 (p. 197).
    pub mreqt23: bool,
}

impl HdlGate {
    /// Starts with the CPU clock low and no request latched. `hc` is the count for
    /// the first edge.
    ///
    /// The clock rises with C0, so an odd `hc` is the phase the chip would have.
    pub fn new(hc: u16) -> Self {
        Self::with_clock(hc, false)
    }

    /// Starts with the given CPU clock level and no request latched. `hc` is the
    /// count for the first edge: odd with a low clock, or even with a high one, is
    /// in step with C0.
    pub fn with_clock(hc: u16, cpu_clk: bool) -> Self {
        Self {
            hc: hc % HC_PER_LINE,
            cpu_clk,
            ioreqtw3: true,
            mreqt23: true,
        }
    }

    /// Is the clock being held high now?
    ///
    /// This is the memory gate OR the port gate, from the present counter, clock,
    /// latches and pins. While it is true, [`Self::clk7_edge`] with the same inputs
    /// leaves the clock high. It is never true while the CPU clock is low.
    pub fn contention(&self, p: Pins, border_n: bool) -> bool {
        self.memory_gate(p, border_n) || self.io_gate(p, border_n)
    }

    /// Runs one 7 MHz period. Returns whether the CPU clock changed level.
    ///
    /// `p` and `border_n` are the levels just before the edge this call may make.
    ///
    /// The gates see `hc` as it is on entry, and `hc` steps afterwards, held or
    /// not. On entry it must therefore be the count this edge belongs to. C2 and
    /// C3 change as C0 falls, and the wait must be in place before that edge can
    /// pull the clock low (p. 192). Figure 18-3 (p. 191) shows the same: a T1 whose
    /// falling edge meets the start of the wait is held, and the clock falls in
    /// the same period that the wait ends.
    pub fn clk7_edge(&mut self, p: Pins, border_n: bool) -> bool {
        let held = self.contention(p, border_n);
        self.hc = (self.hc + 1) % HC_PER_LINE;
        if held {
            return false;
        }

        // With no wait, CPUCLK is C0, which changes on every 7 MHz period.
        // Toggling gives the same result from any state the chip can be in, and
        // also lets a caller start with the clock out of step with C0.
        self.cpu_clk = !self.cpu_clk;
        if self.cpu_clk {
            self.ioreqtw3 = p.ioreq_n();
            self.mreqt23 = p.mreq_n;
        }
        true
    }

    /// NOR(C2, C3): the figure's shared wait signal, low for six C0 cycles in
    /// every eight (p. 192).
    fn clk_wait_n(&self) -> bool {
        let c2 = self.hc & 0b0100 != 0;
        let c3 = self.hc & 0b1000 != 0;
        nor(&[c2, c3])
    }

    /// The memory contention gate, high to hold the clock.
    ///
    /// An active /IOREQ forces both address gates low, as if A14 were high and
    /// A15 low. This is the built-in "dead cockroach" (pp. 202 and 206).
    fn memory_gate(&self, p: Pins, border_n: bool) -> bool {
        let a14 = p.a & 0x4000 != 0;
        let a15 = p.a & 0x8000 != 0;
        let ioreq = !p.ioreq_n();

        let a14_gate = nor(&[a14, ioreq]);
        let a15_gate = nor(&[ioreq, !a15]);
        // Drawn as a NOR and an inverter: one wide NOR split in two (p. 203).
        let cancel = !nor(&[!border_n, !self.ioreqtw3, !self.mreqt23, !self.cpu_clk]);

        nor(&[a14_gate, a15_gate, cancel, self.clk_wait_n()])
    }

    /// The port contention gate, high to hold the clock.
    ///
    /// Earlier ULAs gave this gate its own faulty wait signal. The 6C001 feeds it
    /// the memory wait signal instead (p. 206).
    fn io_gate(&self, p: Pins, border_n: bool) -> bool {
        nor(&[
            self.clk_wait_n(),
            !border_n,
            !self.cpu_clk,
            p.ioreq_n(),
            !self.ioreqtw3,
        ])
    }
}

/// A NOR gate: high only when every input is low.
fn nor(inputs: &[bool]) -> bool {
    !inputs.contains(&true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISPLAY: bool = true;
    const BORDER: bool = false;

    /// Extra T-states for a T1 whose rising edge is at counts 1, 3, 5 ... 15 of
    /// the 16-count fetch period. That is `hc` on entry to the call that makes the
    /// edge; on return it is one more.
    ///
    /// Figure 18-3 (p. 191) draws five of these. The T1s starting at 15 and 1 run
    /// freely. The T1 starting at 3, half a cycle before the wait begins, takes 6
    /// extra; those starting at 5 and 7 take 5 and 4. The rest follow from the
    /// text on p. 192: the wait lasts six cycles in every eight and a T1 is held
    /// until it ends, so each later start waits one T-state less.
    const WAITS: [u32; 8] = [0, 6, 5, 4, 3, 2, 1, 0];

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

    /// Drives the pins the way the Z80 does, one T-state at a time.
    struct Z80 {
        gate: HdlGate,
        pins: Pins,
        border_n: bool,
    }

    impl Z80 {
        /// The next T-state's rising edge will be at count `rise`.
        fn before(rise: u16, border_n: bool) -> Self {
            Self {
                gate: HdlGate::new(rise),
                pins: idle(0),
                border_n,
            }
        }

        /// One T-state, with the pins after its rising and falling edges.
        /// Returns the extra T-states it took.
        fn t_state(&mut self, high: Pins, low: Pins) -> u32 {
            assert!(self.gate.clk7_edge(self.pins, self.border_n));
            assert!(self.gate.cpu_clk, "a T-state starts with a rising edge");
            self.pins = high;

            let mut held = 0;
            while !self.gate.clk7_edge(self.pins, self.border_n) {
                held += 1;
                assert!(held < 32, "the clock was never released");
            }
            assert!(!self.gate.cpu_clk);
            self.pins = low;

            assert_eq!(held % 2, 0, "waits are whole T-states");
            held / 2
        }

        /// A three T-state memory read or write (Figure 18-3, p. 191).
        fn memory(&mut self, a: u16) -> [u32; 3] {
            [
                self.t_state(idle(a), mreq(a)),
                self.t_state(mreq(a), mreq(a)),
                self.t_state(mreq(a), idle(a)),
            ]
        }

        /// A port access: T1, T2, Tw, T3. /IORQ falls after T2's rising edge and
        /// rises in the second half of T3 (Figure 18-11, p. 202).
        fn port(&mut self, a: u16) -> [u32; 4] {
            [
                self.t_state(idle(a), idle(a)),
                self.t_state(iorq(a), iorq(a)),
                self.t_state(iorq(a), iorq(a)),
                self.t_state(iorq(a), idle(a)),
            ]
        }
    }

    /// Every rising-edge count in a line, with its place in the wait table.
    fn rises() -> impl Iterator<Item = (u16, usize)> {
        (1..HC_PER_LINE)
            .step_by(2)
            .map(|rise| (rise, usize::from(rise % 16 / 2)))
    }

    #[test]
    fn memory_wait_matches_the_book_at_all_eight_phases() {
        for (rise, phase) in rises() {
            for a in [0x4000, 0x5AFF, 0x7FFF] {
                let waits = Z80::before(rise, DISPLAY).memory(a);
                // T2 and T3 always run on without a wait (p. 192).
                assert_eq!(waits, [WAITS[phase], 0, 0], "T1 at {rise}, {a:04X}");
            }
        }
    }

    #[test]
    fn back_to_back_reads_match_figure_18_3() {
        // The figure's three rows: T1 starts at three C0 cycles in a row. The
        // first two get a free read, then a second read that waits.
        let mut top = Z80::before(15, DISPLAY);
        assert_eq!(top.memory(0x4000), [0, 0, 0]);
        assert_eq!(top.memory(0x4000), [5, 0, 0]);

        let mut middle = Z80::before(1, DISPLAY);
        assert_eq!(middle.memory(0x4000), [0, 0, 0]);
        assert_eq!(middle.memory(0x4000), [4, 0, 0]);

        let mut bottom = Z80::before(3, DISPLAY);
        assert_eq!(bottom.memory(0x4000), [6, 0, 0]);
    }

    #[test]
    fn border_never_waits() {
        for (rise, _) in rises() {
            assert_eq!(Z80::before(rise, BORDER).memory(0x4000), [0; 3]);
            assert_eq!(Z80::before(rise, BORDER).port(0x00FE), [0; 4]);
            assert_eq!(Z80::before(rise, BORDER).port(0x40FF), [0; 4]);
        }
    }

    #[test]
    fn uncontended_memory_never_waits() {
        for (rise, _) in rises() {
            for a in [0x0000, 0x3FFF, 0x8000, 0xBFFF, 0xC000, 0xFFFF] {
                let waits = Z80::before(rise, DISPLAY).memory(a);
                assert_eq!(waits, [0; 3], "T1 at {rise}, {a:04X}");
            }
        }
    }

    #[test]
    fn ula_port_waits_in_t2_and_only_once() {
        // The port wait uses the memory wait signal (p. 206) but acts on T2, one
        // T-state after T1. Tw and T3 then run on (p. 195).
        for (rise, phase) in rises() {
            for a in [0x00FE, 0x80FE, 0xC0FE] {
                let waits = Z80::before(rise, DISPLAY).port(a);
                let t2 = WAITS[(phase + 1) % 8];
                assert_eq!(waits, [0, t2, 0, 0], "T1 at {rise}, {a:04X}");
            }
        }
    }

    #[test]
    fn ula_port_with_a_contended_address_waits_as_memory_first() {
        // The address trips the memory handler in T1 and the port handler acts in
        // T2. IOREQTW3 then stops both (p. 202).
        for (rise, phase) in rises() {
            let waits = Z80::before(rise, DISPLAY).port(0x40FE);
            let t2 = WAITS[(phase + 1 + WAITS[phase] as usize) % 8];
            assert_eq!(waits, [WAITS[phase], t2, 0, 0], "T1 at {rise}");
        }
    }

    #[test]
    fn other_port_waits_only_on_its_address() {
        // With A0 high /IOREQ never goes low, so nothing cancels the memory
        // handler and every T-state can wait (pp. 195-196).
        for (rise, phase) in rises() {
            assert_eq!(Z80::before(rise, DISPLAY).port(0x00FF), [0; 4]);

            let waits = Z80::before(rise, DISPLAY).port(0x40FF);
            let mut at = phase;
            for (t, wait) in waits.into_iter().enumerate() {
                assert_eq!(wait, WAITS[at], "T1 at {rise}, state {t}");
                at = (at + 1 + wait as usize) % 8;
            }
        }
    }

    #[test]
    fn both_handlers_agree_on_a_ula_port_access() {
        // "Two independent circuits taking identical control" (p. 206). This
        // holds because /MREQ is inactive during a port access.
        for hc in 0..HC_PER_LINE {
            for bits in 0..8 {
                let mut gate = HdlGate::with_clock(hc, bits & 1 != 0);
                gate.ioreqtw3 = bits & 2 != 0;
                let border_n = bits & 4 != 0;
                for a in [0x00FE, 0x40FE, 0x80FE, 0xC0FE] {
                    let p = iorq(a);
                    assert_eq!(gate.memory_gate(p, border_n), gate.io_gate(p, border_n));
                }
            }
        }
    }

    #[test]
    fn held_clock_stays_high_while_the_counter_runs() {
        let p = idle(0x4000);
        let mut gate = HdlGate::with_clock(4, true);
        for hc in 4..16 {
            assert_eq!(gate.hc, hc);
            assert!(gate.contention(p, DISPLAY));
            assert!(!gate.clk7_edge(p, DISPLAY));
            assert!(gate.cpu_clk);
        }
        assert_eq!(gate.hc, 16);
        assert!(!gate.contention(p, DISPLAY));
        assert!(gate.clk7_edge(p, DISPLAY), "released as C2 and C3 go low");
        assert_eq!(gate.hc, 17);
        assert!(!gate.cpu_clk);
    }

    #[test]
    fn a_low_clock_is_never_held() {
        for hc in 0..HC_PER_LINE {
            let gate = HdlGate::new(hc);
            assert!(!gate.contention(idle(0x4000), DISPLAY));
            assert!(!gate.contention(iorq(0x00FE), DISPLAY));
        }
    }

    #[test]
    fn free_clock_changes_every_period_and_the_counter_wraps() {
        let mut gate = HdlGate::new(HC_PER_LINE - 1);
        for hc in [447, 0, 1, 2] {
            assert_eq!(gate.hc, hc);
            assert!(gate.clk7_edge(idle(0), DISPLAY));
            assert_eq!(gate.cpu_clk, hc % 2 == 1);
        }
    }

    #[test]
    fn cpu_clock_is_always_c0_or_a_wait() {
        // The output gate of Figure 18-15, checked after every period of a line
        // with the address held in contended memory.
        for p in [idle(0), idle(0x4000), iorq(0x00FE), iorq(0x40FF)] {
            let mut gate = HdlGate::new(1);
            for _ in 0..HC_PER_LINE {
                let was_high = gate.cpu_clk;
                let c0 = gate.hc & 1 != 0;
                let wait = gate.contention(p, DISPLAY);
                gate.clk7_edge(p, DISPLAY);
                assert_eq!(gate.cpu_clk, c0 || wait);
                assert!(was_high || c0, "the clock only rises with C0");
            }
        }
    }

    #[test]
    fn latches_take_requests_only_when_the_clock_rises() {
        let mut gate = HdlGate::with_clock(16, true);
        gate.clk7_edge(mreq(0x4000), DISPLAY);
        assert!(gate.mreqt23, "a falling edge must not latch");
        gate.clk7_edge(mreq(0x4000), DISPLAY);
        assert!(!gate.mreqt23);
        assert!(gate.ioreqtw3);

        let mut gate = HdlGate::new(1);
        gate.clk7_edge(iorq(0x00FF), DISPLAY);
        assert!(gate.ioreqtw3, "the ULA doesn't answer odd ports");
        let mut gate = HdlGate::new(1);
        gate.clk7_edge(iorq(0x00FE), DISPLAY);
        assert!(!gate.ioreqtw3);
    }
}
