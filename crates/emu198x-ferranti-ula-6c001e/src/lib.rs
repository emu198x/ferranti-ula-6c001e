//! Ferranti 6C001E ULA wrapper.
//!
//! The main source is Chris Smith's *The ZX Spectrum ULA*, cited by chapter or
//! page where the code follows it.

#[doc(hidden)]
pub mod hdl_model;

use emu198x_bus_sinclair_zx_spectrum::MemoryBus;
use emu198x_bus_sinclair_zx_spectrum::Ula;
use emu198x_bus_sinclair_zx_spectrum::timing::{self, FrameTiming};
use emu198x_sinclair_zx_spectrum_ula::{
    self as ula_engine, DELAY_TABLE_48K, FreeRun, UlaEngine, UlaPlus,
};

/// Ferranti 6C001E ULA — the 48K ZX Spectrum's custom chip.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct FerrantiUla {
    engine: UlaEngine,
    revision: UlaRevision,

    /// Half-cycle recorder, off unless explicitly armed.
    ///
    /// Records what `tick` was *given* and what it *decided*, from inside
    /// the ULA. That is the only place the question can be answered
    /// without assuming anything about the driver: two separate attempts
    /// to reproduce the driver's tick order in a test harness both got it
    /// wrong by a half-cycle, in opposite directions, and a half-cycle is
    /// exactly the width of the window `IOREQTW3` opens and closes in.
    #[serde(skip)]
    trace: Option<Vec<UlaTick>>,
}

/// One half-cycle as the ULA saw it. `_before` fields are sampled prior to
/// the contention decision, which is the state that decision was made on.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UlaTick {
    pub pixel: u16,
    pub video: bool,
    pub addr: u16,
    pub mreq: bool,
    pub iorq: bool,
    pub clock_high_before: bool,
    pub ioreq_tw3_before: bool,
    pub mreq_t23_before: bool,
    /// `UlaEngine::mcycle_fall` as the decision saw it. Already advanced for
    /// this half-cycle — unlike the `_before` fields, that *is* the state the
    /// decision was made on.
    pub mcycle_fall: u8,
    pub cpu_clock_after: bool,
}

/// Which family of the 48K-class Ferranti ULA this machine carries.
///
/// Per Smith Chapter 24, six ULA revisions exist (5C102E / 5C112E /
/// 6C001E-6 / 6C001E-7 / 6C011E / 7K010E-5), but only one boundary
/// is *software-visible*: the EAR-feedback bit on port $FE differs
/// between the 5C family (Issue 1 + Issue 2 boards) and the 6C
/// family (Issue 3 + Issue 4 boards). 5C/6C subvariants within each
/// family differ only in DRAM-margin handling — invisible to
/// software. The 128K's 7K010E lives on its own ULA crate
/// (`sinclair-ula-7k010e`); this enum only covers the 48K-class.
///
/// **Variant order is load-bearing for serde.** `Ferranti5C` maps
/// to where `Issue2` was; `Ferranti6C` to where `Issue3` was. Both
/// are still tag index 0 / 1 in postcard, so on-the-wire snapshot
/// bytes remain byte-identical across this rename.
///
/// Mapped to historical board issues:
/// - `Ferranti5C` — used in Issue 1 + Issue 2 boards. EAR
///   feedback (bit 6 of `$FE` read) reflects `(MIC | EAR)` from the
///   last write. Games detect the family by writing `$08` to `$FE`
///   and reading bit 6 back as `1`.
/// - `Ferranti6C` — used in Issue 3, Issue 4, and most later 48K
///   boards. EAR feedback reflects only the `EAR` bit; `MIC`
///   alone does not drive bit 6 high.
///
/// See `knowledge/decisions/spectrum-architecture-review.md` for
/// the rationale on tying revision identity to the ULA chip rather
/// than the PCB issue number.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum UlaRevision {
    /// 5C102E (Issue 1) or 5C112E (Issue 2). EAR feedback = MIC | EAR.
    Ferranti5C,
    /// 6C001E (Issue 3+). EAR feedback = EAR only.
    Ferranti6C,
}

impl FerrantiUla {
    pub fn new(revision: UlaRevision) -> Self {
        Self {
            engine: UlaEngine::new(&ula_engine::CONFIG_48K),
            revision,
            trace: None,
        }
    }

    #[must_use]
    pub const fn revision(&self) -> UlaRevision {
        self.revision
    }

    #[must_use]
    pub fn border_color(&self) -> u8 {
        self.engine.border
    }

    /// The speaker bit (bit 4) of the last write to port `$FE`.
    #[must_use]
    pub fn speaker(&self) -> bool {
        self.engine.beeper
    }

    /// Fits a ULAplus to the chip, or takes it out with `None`. The machine
    /// saves one apart from the rest of the chip; see
    /// [`UlaEngine::set_ulaplus`].
    pub fn set_ulaplus(&mut self, ulaplus: Option<UlaPlus>) {
        self.engine.set_ulaplus(ulaplus);
    }

    /// The ULAplus, if one is fitted.
    #[must_use]
    pub fn ulaplus(&self) -> Option<&UlaPlus> {
        self.engine.ulaplus()
    }

    /// The ULAplus, to write to. Call [`Self::settle`] first.
    pub fn ulaplus_mut(&mut self) -> Option<&mut UlaPlus> {
        self.engine.ulaplus_mut()
    }

    /// Debug raster probe: `(scan, pixel, video, idle, bus_data)`. Used by
    /// floating-bus / interrupt-phase investigations to map a frame
    /// T-state onto the ULA's internal beam position.
    #[doc(hidden)]
    #[must_use]
    pub fn debug_raster(&self) -> (u16, u16, bool, bool, u8) {
        (
            self.engine.scan,
            self.engine.pixel,
            self.engine.video,
            self.engine.idle,
            self.engine.bus_data,
        )
    }

    /// Arm the half-cycle recorder, discarding anything already held.
    #[doc(hidden)]
    pub fn debug_trace_start(&mut self) {
        self.trace = Some(Vec::new());
    }

    /// Take the recording and disarm.
    #[doc(hidden)]
    pub fn debug_trace_take(&mut self) -> Vec<UlaTick> {
        self.trace.take().unwrap_or_default()
    }

    /// Reinstall the 48K timing config after a snapshot restore.
    ///
    /// `UlaEngine::config` is `#[serde(skip)]` and falls back to the
    /// 48K config on deserialise. The Ferranti happens to want the 48K
    /// config too, so this method is currently a structural mirror of
    /// the 128K and Amstrad cases — it documents that every variant
    /// must reattach explicitly rather than relying on the fallback,
    /// so the pattern doesn't silently break if the default ever
    /// changes.
    pub fn reattach_config(&mut self) {
        self.engine.set_config(&ula_engine::CONFIG_48K);
    }

    /// Compute the EAR feedback bit (bit 6) for a port-$FE read.
    ///
    /// With no tape signal driving the EAR line, real hardware reflects
    /// the last write to port $FE back onto bit 6 — but the 5C-family
    /// (Issue 1/2) and 6C-family (Issue 3+) boards do this differently:
    ///
    /// - **Ferranti 5C** (Issue 1/2): bit 6 reads as `(MIC | EAR)` from
    ///   the last write. Either bit 3 (MIC) or bit 4 (EAR) being high
    ///   drives bit 6 high.
    /// - **Ferranti 6C** (Issue 3+): bit 6 reads as just `EAR` from the
    ///   last write. Bit 3 (MIC) alone does not set bit 6 high.
    ///
    /// Games that probe the ULA family use exactly this distinction:
    /// write `$08` to `$FE`, read back, and check bit 6.
    fn ear_feedback_bit(&self) -> u8 {
        let beeper_bit = self.engine.beeper;
        let mic_bit = self.engine.mic;
        let high = match self.revision {
            UlaRevision::Ferranti5C => beeper_bit || mic_bit,
            UlaRevision::Ferranti6C => beeper_bit,
        };
        if high { 0x40 } else { 0x00 }
    }
}

impl FerrantiUla {
    /// Advances one half-cycle like [`Ula::tick`], but may leave its drawing
    /// owed. The clock, interrupt and contention are always up to date.
    ///
    /// Call [`Self::settle`] before anything changes screen memory, the screen
    /// shown or the border; before anything reads the framebuffer, the
    /// floating bus or the raster; and before `end_frame` or saving a state.
    #[inline]
    pub fn tick_owing(
        &mut self,
        memory: &dyn MemoryBus,
        cpu_addr: u16,
        cpu_mreq: bool,
        cpu_iorq: bool,
        cpu_rfsh: bool,
        framebuffer: &mut [u8],
    ) {
        self.step::<true>(memory, cpu_addr, cpu_mreq, cpu_iorq, cpu_rfsh, framebuffer);
    }

    /// How long the CPU may run without [`Self::tick_owing`], as long as it
    /// stops at any port, and at a contended address while `contended` is set.
    /// A refresh address in screen memory makes snow, so it must be ticked too.
    #[inline]
    #[must_use]
    pub fn free_run(&self) -> FreeRun {
        let mut free = self.engine.free_run(0);
        if self.engine.must_draw_now(None) || self.trace.is_some() {
            free.half_cycles = 0;
        }
        free
    }

    /// Lets half-cycles from [`Self::free_run`] pass at once, leaving their
    /// drawing owed. The strobes are those before the CPU's last half-cycle.
    #[inline]
    pub fn pass_unheld(&mut self, half_cycles: u32, cpu_mreq: bool, cpu_iorq: bool) {
        self.engine.pass_unheld(half_cycles, cpu_mreq, cpu_iorq);
    }

    /// Draws everything [`Self::tick_owing`] left owed.
    #[inline]
    pub fn settle(&mut self, memory: &dyn MemoryBus, framebuffer: &mut [u8]) {
        self.engine.settle(memory, framebuffer);
    }

    #[inline]
    fn step<const OWING: bool>(
        &mut self,
        memory: &dyn MemoryBus,
        cpu_addr: u16,
        cpu_mreq: bool,
        cpu_iorq: bool,
        cpu_rfsh: bool,
        framebuffer: &mut [u8],
    ) {
        let e = &mut self.engine;
        let pixel = e.pixel;
        // The clock waits while C2 or C3 is high (Smith p192). Evaluate that
        // for the upcoming count, not the fetch edge.
        let phase = (usize::from(pixel) + 1) & 0x0f;

        // Diagnostic count of strobe-free falling edges. Before the
        // decision, and before `tick_rendering`, because it names *this*
        // half-cycle rather than the one just finished — see
        // `UlaEngine::track_mcycle_fall`. Outside the contention window for
        // the same reason the latches are: it clocks on every `CPUClk` edge,
        // border or not, and an M-cycle straddling the window's edge must
        // arrive with its position already correct.
        e.track_mcycle_fall(cpu_addr, cpu_mreq, cpu_iorq);

        // /Border opens at counter 0; the first fetch is at counter 8.
        // Use the physical counter, independent of the rendering latch.
        let contend_window =
            e.scan < ula_engine::CONTENDED_LINES && e.pixel < ula_engine::CONTENDED_PIXELS_PER_LINE;

        // Snow: a CPU refresh with I in screen-RAM range collides with
        // the video fetch (the Ferranti ULA ignores /RFSH). gap #12.
        let snow = ula_engine::snow_address(cpu_rfsh, cpu_addr);

        // Rendering: video fetch, pixel output, counters, interrupt
        if OWING && !e.must_draw_now(snow) && self.trace.is_none() {
            e.count_without_drawing();
        } else {
            e.tick_rendering(memory, framebuffer, snow);
        }

        // State as it stands before the contention decision, kept for the
        // recorder. Cheap enough to take unconditionally; the push is what
        // is gated.
        let before = (
            pixel & 0x0f,
            e.video,
            e.z80_clock_high,
            e.ioreq_tw3,
            e.mreq_t23,
        );

        // The ULA answers every even port: its request is A0 OR /IORQ (Smith
        // p196). A ULAplus adds its own two.
        let mut ula_io = cpu_addr & 1 == 0;
        if cpu_iorq && e.is_ulaplus_port(cpu_addr) {
            ula_io = true;
        }

        // The contention handler of Smith Figure 18-15 (p206). `hdl_model` has
        // the same circuit gate by gate, and `tests/clock_hold.rs` compares them.
        //
        // The figure latches /MREQ and the port request as the CPU clock rises,
        // into MREQT23 and IOREQTW3. Only a falling edge can be held, and on that
        // tick the engine's `z80_*_prev` are the pins as they were at the rising
        // edge before it, which is what those latches hold. The engine's own
        // `mreq_t23` and `ioreq_tw3` are not used: they take the pins at the
        // falling edge, so one access would cancel the wait of the next.
        let mreq_latched = e.z80_mreq_prev;
        let port_latched = ula_io && e.z80_iorq_prev;

        // A contended address waits until its /MREQ is latched. An odd port never
        // latches anything, so it can wait in every T-state.
        let memory_wait = memory.is_contended(cpu_addr) && !mreq_latched;
        let port_wait = ula_io && cpu_iorq;

        let hold = contend_window
            && DELAY_TABLE_48K[phase]
            && e.gate_arms_this_halfcycle()
            && !port_latched
            && (memory_wait || port_wait);
        e.cpu_clock = !hold;

        // Record before `track_z80_clock` advances the latches, so the
        // captured state is the state the decision above was made on.
        if let Some(trace) = &mut self.trace {
            trace.push(UlaTick {
                pixel: before.0,
                video: before.1,
                addr: cpu_addr,
                mreq: cpu_mreq,
                iorq: cpu_iorq,
                clock_high_before: before.2,
                ioreq_tw3_before: before.3,
                mreq_t23_before: before.4,
                mcycle_fall: self.engine.mcycle_fall,
                cpu_clock_after: self.engine.cpu_clock,
            });
        }

        let e = &mut self.engine;
        // Track Z80 clock phase
        e.track_z80_clock(cpu_iorq, cpu_mreq, cpu_iorq && ula_io);
    }
}

impl Ula for FerrantiUla {
    fn tick(
        &mut self,
        memory: &dyn MemoryBus,
        cpu_addr: u16,
        cpu_mreq: bool,
        cpu_iorq: bool,
        cpu_rfsh: bool,
        framebuffer: &mut [u8],
    ) {
        self.step::<false>(memory, cpu_addr, cpu_mreq, cpu_iorq, cpu_rfsh, framebuffer);
    }

    fn cpu_clock_active(&self) -> bool {
        self.engine.cpu_clock
    }

    fn interrupt_active(&self) -> bool {
        self.engine.int_active
    }

    fn floating_bus(&self) -> u8 {
        if self.engine.idle {
            0xFF
        } else {
            self.engine.bus_data
        }
    }

    fn read_fe(&self, port: u16, keyboard: &[u8; 8]) -> u8 {
        // Start with the shared engine's keyboard + high-bit result.
        // Bit 6 (EAR) needs revision-specific handling — the shared
        // engine always returns bit 6 high, which is only correct when
        // the tape input is idle on a Ferranti6C board with no recent
        // writes.
        let mut val = self.engine.read_fe(port, keyboard);
        val &= !0x40; // clear bit 6 so we can set it based on the revision
        val |= self.ear_feedback_bit();
        val
    }

    fn write_fe(&mut self, val: u8) {
        self.engine.write_fe(val);
    }

    fn frame_timing(&self) -> &FrameTiming {
        &timing::TIMING_48K
    }

    fn end_frame(&mut self) {
        self.engine.end_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The half-cycle recorder must capture the state each contention
    /// decision was made *on*, not the state left behind after it.
    ///
    /// This is not hypothetical. The recorder first captured `pixel`
    /// after `tick_rendering` had advanced it, while the phase the gate
    /// consults is computed before — a one-pixel skew that exactly
    /// cancelled a known table rotation and made the engine and the HDL
    /// model appear to agree perfectly when they did not. The check that
    /// caught it lives in `machine-sinclair-zx-spectrum-48k`'s
    /// differential, which is `#[ignore]`d because it needs a real ROM.
    /// Nothing about the recorder needs one, so the guard belongs here
    /// where it runs.
    #[test]
    fn the_recorder_captures_the_state_each_decision_was_made_on() {
        use emu198x_bus_sinclair_zx_spectrum::timing;

        let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
        let mut fb = vec![0; timing::SCREEN_WIDTH * timing::SCREEN_HEIGHT];

        ula.engine.scan = 100;
        ula.engine.pixel = 0;
        let first_pixel = ula.engine.pixel;

        ula.debug_trace_start();
        for _ in 0..8 {
            Ula::tick(
                &mut ula,
                &ContendedMemory,
                0x4000,
                true,
                false,
                false,
                &mut fb,
            );
        }
        let trace = ula.debug_trace_take();

        assert_eq!(trace.len(), 8, "one entry per tick, no more and no less");
        for (i, tick) in trace.iter().enumerate() {
            assert_eq!(
                tick.pixel,
                first_pixel + i as u16,
                "entry {i} must hold the pixel the decision was made on; \
                 an off-by-one here is the skew that hid a real disagreement",
            );
            assert_eq!(tick.addr, 0x4000, "entry {i} must record the CPU address");
            assert!(tick.mreq, "entry {i} must record /MREQ as asserted");
            assert!(!tick.iorq, "entry {i} must record /IORQ as idle");
        }

        assert!(
            ula.debug_trace_take().is_empty(),
            "taking the recording must also disarm it",
        );
    }

    /// The clock waits while C2 or C3 is high (Smith p192), judged on the
    /// upcoming count. Tested for both CPU edge parities at every count.
    #[test]
    fn effective_delay_table() {
        let waits = |count: usize| (count + 1) & 0b1100 != 0;
        for arrival in 0..16u16 {
            for arms_now in [false, true] {
                let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
                ula.engine.scan = 100;
                ula.engine.pixel = 128 + arrival;
                ula.engine.z80_clock_high = !arms_now;
                let mut fb = vec![0; timing::SCREEN_WIDTH * timing::SCREEN_HEIGHT];
                let initial = u32::from(!arms_now);
                let mut expected = initial;
                while waits(usize::from(arrival) + expected as usize) {
                    expected += 1;
                }
                let mut actual = 0;
                loop {
                    let arming = ula.engine.gate_arms_this_halfcycle();
                    ula.tick(&ContendedMemory, 0x4000, false, false, false, &mut fb);
                    if arming && ula.cpu_clock_active() {
                        break;
                    }
                    actual += 1;
                    assert!(actual < 32, "clock must resume");
                }
                assert_eq!(actual, expected, "counter={arrival} arms_now={arms_now}");
            }
        }
    }

    use emu198x_bus_sinclair_zx_spectrum::timing;

    struct ContendedMemory;

    impl MemoryBus for ContendedMemory {
        fn read(&self, _addr: u16) -> u8 {
            0
        }

        fn write(&mut self, _addr: u16, _value: u8) {}

        fn is_contended(&self, _addr: u16) -> bool {
            true
        }
    }

    /// Committing an access must suppress contention that would
    /// otherwise fire — the `/MREQT23` term (Smith Chapter 18, pp.
    /// 192-193 and 197).
    ///
    /// Keying the gate off `MREQ` being inactive *right now* also matches
    /// the trailing T-state of a memory cycle, where the contended
    /// address is still on the bus, so every M-cycle past `M1` was
    /// charged a second full 8-T-state rotation. `M1` hid the fault: the
    /// cycle following its access is the refresh, whose address is
    /// uncontended, so single-M-cycle instructions measured exact while
    /// everything else drifted.
    ///
    /// Written as a differential rather than a fixed expectation. Two
    /// runs are driven from the same point with the same pin sequence
    /// except that one asserts `MREQ` to commit an access; the pixel
    /// counter advances whether or not the CPU clock is held, so the runs
    /// stay phase-aligned and are directly comparable. The test demands
    /// a tick where the committed run runs and the uncommitted run
    /// stalls. A gate without `MREQT23` produces identical traces —
    /// once `MREQ` is low again it has no memory of the access — so this
    /// cannot pass vacuously, and it does fail against the old gate.
    #[test]
    fn a_committed_access_suppresses_contention_that_would_otherwise_fire() {
        fn clock_trace(commit: bool) -> Vec<bool> {
            let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
            let mut fb = vec![0; timing::SCREEN_WIDTH * timing::SCREEN_HEIGHT];
            let tick = |ula: &mut _, mreq: bool, fb: &mut [u8]| {
                Ula::tick(ula, &ContendedMemory, 0x4000, mreq, false, false, fb);
            };

            // Into the contended window, then on to the free window that
            // releases the CPU — the delay table ends a stall, not MREQ.
            for _ in 0..256 {
                tick(&mut ula, false, &mut fb);
                if !ula.cpu_clock_active() {
                    break;
                }
            }
            for _ in 0..256 {
                tick(&mut ula, false, &mut fb);
                if ula.cpu_clock_active() {
                    break;
                }
            }

            // Optionally commit an access, then record what the gate does
            // once MREQ is low again in both runs.
            for _ in 0..3 {
                tick(&mut ula, commit, &mut fb);
            }
            (0..6)
                .map(|_| {
                    tick(&mut ula, false, &mut fb);
                    ula.cpu_clock_active()
                })
                .collect()
        }

        let committed = clock_trace(true);
        let uncommitted = clock_trace(false);

        assert!(
            uncommitted.iter().any(|running| !running),
            "the uncommitted run should stall, or the comparison proves nothing"
        );
        assert!(
            committed
                .iter()
                .zip(&uncommitted)
                .any(|(with, without)| *with && !*without),
            "committing an access did not suppress any contention: the \
             /MREQT23 term is missing, and the gate re-arms in the trailing \
             T-state, charging a second rotation to every M-cycle past M1\n\
             committed:   {committed:?}\n\
             uncommitted: {uncommitted:?}"
        );
    }

    fn empty_keyboard() -> [u8; 8] {
        [0xFF; 8]
    }

    #[test]
    fn ferranti6c_ear_reflects_only_bit4() {
        let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);

        // Write $00: everything clear. Bit 6 should be low.
        ula.write_fe(0x00);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x00);

        // Write $08 (MIC only): on Ferranti6C, bit 6 stays low.
        ula.write_fe(0x08);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x00);

        // Write $10 (EAR only): bit 6 goes high.
        ula.write_fe(0x10);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x40);

        // Write $18 (MIC + EAR): bit 6 stays high.
        ula.write_fe(0x18);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x40);
    }

    #[test]
    fn ferranti5c_ear_reflects_mic_or_ear() {
        let mut ula = FerrantiUla::new(UlaRevision::Ferranti5C);

        // Write $00: everything clear. Bit 6 should be low.
        ula.write_fe(0x00);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x00);

        // Write $08 (MIC only): on Ferranti5C, bit 6 goes high.
        // This is the key distinction from Ferranti6C.
        ula.write_fe(0x08);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x40);

        // Write $10 (EAR only): bit 6 stays high.
        ula.write_fe(0x10);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x40);

        // Write $18 (MIC + EAR): bit 6 stays high.
        ula.write_fe(0x18);
        assert_eq!(ula.read_fe(0xFFFE, &empty_keyboard()) & 0x40, 0x40);
    }

    /// Memory with nothing contended, for driving the ULA where the
    /// address must not be what stalls the CPU.
    struct UncontendedMemory;

    impl MemoryBus for UncontendedMemory {
        fn read(&self, _addr: u16) -> u8 {
            0
        }

        fn write(&mut self, _addr: u16, _value: u8) {}

        fn is_contended(&self, _addr: u16) -> bool {
            false
        }
    }

    /// Memory whose every byte names its own address, so a value seen on
    /// the ULA's data bus says which address the ULA fetched. `$4000`
    /// reads `$40`, `$5800` reads `$58`, `$4001` reads `$41`. Only
    /// `$4000..=$7FFF` is contended, as on the 48K.
    struct AddressedMemory;

    impl MemoryBus for AddressedMemory {
        fn read(&self, addr: u16) -> u8 {
            (addr ^ (addr >> 8)) as u8
        }

        fn write(&mut self, _addr: u16, _value: u8) {}

        fn is_contended(&self, addr: u16) -> bool {
            (0x4000..0x8000).contains(&addr)
        }
    }

    fn framebuffer() -> Vec<u8> {
        vec![0; timing::SCREEN_WIDTH * timing::SCREEN_HEIGHT]
    }

    /// A ULA placed at a raster position, with the CPU clock about to
    /// run the given phase.
    fn ula_at(scan: u16, pixel: u16) -> FerrantiUla {
        let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
        ula.engine.scan = scan;
        ula.engine.pixel = pixel;
        ula
    }

    #[test]
    fn a_new_ula_reports_its_revision_and_power_on_state() {
        for revision in [UlaRevision::Ferranti5C, UlaRevision::Ferranti6C] {
            let ula = FerrantiUla::new(revision);
            assert_eq!(ula.revision(), revision);
            assert_eq!(
                ula.border_color(),
                7,
                "the engine powers on with a white border"
            );
            assert!(!ula.speaker(), "the speaker bit starts low");
            assert!(ula.cpu_clock_active(), "the CPU clock starts running");
            assert!(!ula.interrupt_active(), "INT starts released");
            assert_eq!(ula.floating_bus(), 0xFF, "the bus starts idle");
            assert_eq!(ula.debug_raster(), (0, 0, false, true, 0xFF));
        }
    }

    #[test]
    fn writing_port_fe_sets_the_border_from_bits_0_to_2_and_the_speaker_from_bit_4() {
        let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);

        ula.write_fe(0x15);
        assert_eq!(ula.border_color(), 5);
        assert!(ula.speaker(), "bit 4 set drives the speaker high");

        // MIC (bit 3) alone is not the speaker, and bits 5-7 are not
        // border colour.
        ula.write_fe(0xEA);
        assert_eq!(ula.border_color(), 2);
        assert!(!ula.speaker(), "bit 4 clear drives the speaker low");
    }

    #[test]
    fn reading_port_fe_returns_the_selected_keyboard_rows_with_bits_5_and_7_high() {
        let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
        ula.write_fe(0x00);
        let mut keyboard = empty_keyboard();
        // Row 0 (high byte bit 0 low) with its bit-0 key held down, and
        // row 1 with its bit-1 key held down.
        keyboard[0] = 0xFE;
        keyboard[1] = 0xFD;

        assert_eq!(
            ula.read_fe(0xFEFE, &keyboard),
            0xBE,
            "only row 0 is selected, so only its key reads low",
        );
        assert_eq!(
            ula.read_fe(0xFDFE, &keyboard),
            0xBD,
            "only row 1 is selected, so only its key reads low",
        );
        assert_eq!(
            ula.read_fe(0xFCFE, &keyboard),
            0xBC,
            "two selected rows are ANDed together",
        );
        assert_eq!(
            ula.read_fe(0xFFFE, &keyboard),
            0xBF,
            "no selected row reads as no key pressed",
        );

        // EAR feedback sets bit 6 without disturbing the keyboard bits.
        ula.write_fe(0x10);
        assert_eq!(ula.read_fe(0xFEFE, &keyboard), 0xFE);
    }

    #[test]
    fn the_frame_timing_is_the_48k_frame() {
        let ula = FerrantiUla::new(UlaRevision::Ferranti6C);
        let frame = ula.frame_timing();
        assert_eq!(*frame, timing::TIMING_48K);
        assert_eq!(frame.tstates_per_line, 224);
        assert_eq!(frame.lines_per_frame, 312);
        assert_eq!(frame.tstates_per_frame, 69_888);
    }

    /// The 48K engine raises INT on scan 248 at pixel 1 and drops it at
    /// pixel 65: 64 half-cycles, which must be the 32 T-states the frame
    /// timing reports.
    #[test]
    fn the_interrupt_is_held_for_the_frame_timings_32_t_states_on_scan_248() {
        let mut ula = ula_at(248, 0);
        let mut fb = framebuffer();

        let held: Vec<bool> = (0..80)
            .map(|_| {
                ula.tick(&UncontendedMemory, 0x0000, false, false, false, &mut fb);
                ula.interrupt_active()
            })
            .collect();

        assert!(!held[0], "INT is not yet raised by the tick at pixel 0");
        assert!(held[1], "INT rises on the tick at pixel 1");
        assert!(
            held[1..65].iter().all(|&on| on),
            "INT holds through pixel 64"
        );
        assert!(held[65..].iter().all(|&on| !on), "INT drops at pixel 65");

        let half_cycles = held.iter().filter(|&&on| on).count() as u32;
        assert_eq!(half_cycles, 2 * ula.frame_timing().interrupt_length_tstates);
    }

    #[test]
    fn the_interrupt_is_never_raised_away_from_scan_248() {
        let mut ula = ula_at(247, 0);
        let mut fb = framebuffer();
        for _ in 0..448 {
            ula.tick(&UncontendedMemory, 0x0000, false, false, false, &mut fb);
            assert!(!ula.interrupt_active());
        }
        assert_eq!(
            ula.debug_raster().0,
            248,
            "a whole line moves to the next scan"
        );
    }

    #[test]
    fn end_frame_returns_the_raster_to_the_top_and_counts_the_flash_phase() {
        let mut ula = ula_at(200, 123);
        ula.end_frame();
        let (scan, pixel, ..) = ula.debug_raster();
        assert_eq!((scan, pixel), (0, 0));

        // The flash counter wraps at 32 frames and flash is active for
        // the second half of the cycle.
        let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
        for frame in 1..=32u8 {
            ula.end_frame();
            assert_eq!(ula.engine.flash_counter, frame & 0x1F);
            assert_eq!(
                ula.engine.flash_active,
                (16..32).contains(&frame),
                "flash phase after {frame} frames",
            );
        }
    }

    /// The floating bus carries the byte of each VRAM fetch while the
    /// fetch window is open, and `$FF` while it is idle. On scan 0 the
    /// fetches at pixels 8, 10, 12 and 14 read bitmap `$4000`,
    /// attribute `$5800`, bitmap `$4001` and attribute `$5801`.
    #[test]
    fn the_floating_bus_carries_each_screen_fetch_and_is_ff_when_idle() {
        let mut ula = ula_at(0, 0);
        let mut fb = framebuffer();

        let bus: Vec<u8> = (0..17)
            .map(|_| {
                ula.tick(&AddressedMemory, 0x0000, false, false, false, &mut fb);
                ula.floating_bus()
            })
            .collect();

        assert!(
            bus[..8].iter().all(|&b| b == 0xFF),
            "idle before the fetch window"
        );
        assert_eq!(bus[8], 0x40, "bitmap fetch from $4000");
        assert_eq!(bus[9], 0x40, "the bus holds between fetches");
        assert_eq!(bus[10], 0x58, "attribute fetch from $5800");
        assert_eq!(bus[12], 0x41, "bitmap fetch from $4001");
        assert_eq!(bus[14], 0x59, "attribute fetch from $5801");
        assert_eq!(bus[16], 0xFF, "idle again between fetch groups");

        let (scan, pixel, video, idle, bus_data) = ula.debug_raster();
        assert_eq!((scan, pixel, video, idle), (0, 17, true, true));
        assert_eq!(
            bus_data, 0x59,
            "the raw bus byte is kept under the idle level"
        );
    }

    /// The Ferranti ULA ignores /RFSH, so a refresh in `$4000..=$7FFF`
    /// that begins at fetch phase 3, just before the first fetch's row is
    /// latched, gives that fetch the refresh's row (A0–A6) in its own
    /// column. The line's fetches start at pixel 8; the one checked is the
    /// third column's, at pixel 24, meant to read `$4002`, so the refresh
    /// begins at pixel 19.
    #[test]
    fn a_refresh_beginning_before_a_fetch_in_screen_ram_snows_it() {
        // `rfsh` is driven for the four ticks from pixel `begins`, or from
        // pixel 17 if `None` (already under way at phase 3).
        let fetch_at_pixel_24 = |addr: u16, rfsh: bool, begins: Option<u16>| {
            let mut ula = ula_at(0, 8);
            let mut fb = framebuffer();
            for pixel in 8..25u16 {
                let from = begins.unwrap_or(17);
                let on = rfsh && (from..from + 4).contains(&pixel);
                ula.tick(&AddressedMemory, addr, false, false, on, &mut fb);
            }
            ula.floating_bus()
        };
        let clean = AddressedMemory.read(0x4002);

        assert_eq!(
            fetch_at_pixel_24(0x7F35, true, Some(19)),
            AddressedMemory.read(0x4035),
            "I=$7F, R=$35: row $35, column unchanged"
        );
        assert_eq!(
            fetch_at_pixel_24(0x3F35, true, Some(19)),
            clean,
            "a refresh outside screen RAM leaves the fetch alone",
        );
        assert_eq!(
            fetch_at_pixel_24(0x7F35, false, Some(19)),
            clean,
            "without /RFSH the address is not a refresh",
        );
        assert_eq!(
            fetch_at_pixel_24(0x7F35, true, None),
            clean,
            "a refresh that began earlier doesn't snow this fetch",
        );
    }

    /// Contention is confined to the first 256 pixels of the 192 display
    /// lines. The same contended pin sequence that stalls the CPU inside
    /// that window never stalls it outside.
    #[test]
    fn the_cpu_clock_is_only_withheld_inside_the_contention_window() {
        let stalls = |scan: u16, pixel: u16, ticks: usize, memory: &dyn MemoryBus| {
            let mut ula = ula_at(scan, pixel);
            let mut fb = framebuffer();
            (0..ticks)
                .filter(|_| {
                    ula.tick(memory, 0x4000, false, false, false, &mut fb);
                    !ula.cpu_clock_active()
                })
                .count()
        };

        assert!(
            stalls(100, 0, 256, &ContendedMemory) > 0,
            "the control run must stall, or the others prove nothing",
        );
        assert_eq!(
            stalls(100, 256, 192, &ContendedMemory),
            0,
            "right of the window"
        );
        assert_eq!(
            stalls(192, 0, 448, &ContendedMemory),
            0,
            "below the display"
        );
        assert_eq!(
            stalls(300, 0, 448, &ContendedMemory),
            0,
            "in the top border"
        );
        assert_eq!(
            stalls(100, 0, 256, &UncontendedMemory),
            0,
            "an uncontended address is never held",
        );
    }

    /// The port classes that follow from Smith Figure 18-15: an even port is
    /// answered by the ULA and contended whatever its page, an odd port
    /// on an uncontended page is never contended, and an odd port on a
    /// contended page is.
    #[test]
    fn port_contention_depends_on_the_port_parity_and_the_page() {
        let fitted_stalls = |port: u16, memory: &dyn MemoryBus, ulaplus: bool| {
            let mut stalled = false;
            for arrival in 0..16u16 {
                for arms_first in [false, true] {
                    let mut ula = ula_at(100, 128 + arrival);
                    ula.engine.z80_clock_high = !arms_first;
                    let mut fb = framebuffer();
                    ula.set_ulaplus(ulaplus.then(|| UlaPlus::new(&fb)));
                    // Two strobe-free ticks, then IORQ held; it rises on
                    // an arming half-cycle in one of the two parities.
                    for tick in 0..10 {
                        let iorq = tick >= 2;
                        ula.tick(memory, port, false, iorq, false, &mut fb);
                        stalled |= !ula.cpu_clock_active();
                    }
                }
            }
            stalled
        };
        let stalls_anywhere = |port, memory: &dyn MemoryBus| fitted_stalls(port, memory, false);

        assert!(
            stalls_anywhere(0x00FE, &UncontendedMemory),
            "even, uncontended page"
        );
        assert!(
            stalls_anywhere(0x40FE, &AddressedMemory),
            "even, contended page"
        );
        assert!(
            stalls_anywhere(0x40FF, &AddressedMemory),
            "odd, contended page"
        );
        assert!(
            !stalls_anywhere(0x00FF, &UncontendedMemory),
            "odd, uncontended page"
        );
        for port in [0xBF3B, 0xFF3B] {
            assert!(!stalls_anywhere(port, &UncontendedMemory));
            assert!(
                fitted_stalls(port, &UncontendedMemory, true),
                "a fitted ULAplus's port {port:04X} waits like $FE"
            );
        }
    }

    #[test]
    fn the_recorder_is_off_until_armed_and_rearming_discards_the_old_recording() {
        let mut ula = ula_at(100, 0);
        let mut fb = framebuffer();

        for _ in 0..4 {
            ula.tick(&ContendedMemory, 0x4000, false, false, false, &mut fb);
        }
        assert!(
            ula.debug_trace_take().is_empty(),
            "nothing is recorded unarmed"
        );

        ula.debug_trace_start();
        for _ in 0..3 {
            ula.tick(&ContendedMemory, 0x4000, false, false, false, &mut fb);
        }
        ula.debug_trace_start();
        let mut clocks = Vec::new();
        let mut falls = Vec::new();
        for _ in 0..2 {
            ula.tick(&ContendedMemory, 0x4000, false, false, false, &mut fb);
            clocks.push(ula.cpu_clock_active());
            falls.push(ula.engine.mcycle_fall);
        }

        let trace = ula.debug_trace_take();
        assert_eq!(trace.len(), 2, "re-arming dropped the first three entries");
        for (i, tick) in trace.iter().enumerate() {
            assert_eq!(tick.pixel, 7 + i as u16, "entry {i} pixel");
            assert_eq!(tick.cpu_clock_after, clocks[i], "entry {i} clock decision");
            assert_eq!(tick.mcycle_fall, falls[i], "entry {i} M-cycle position");
        }
    }

    #[test]
    fn reattaching_the_config_leaves_a_running_ula_unchanged() {
        let mut fb_plain = framebuffer();
        let mut fb_reattached = framebuffer();
        let mut plain = ula_at(247, 400);
        plain.write_fe(0x03);
        let mut reattached = plain.clone();
        reattached.reattach_config();

        // Across the end of scan 247, the interrupt on 248, and a frame
        // wrap from the last line.
        for _ in 0..(448 * 66) {
            plain.tick(&AddressedMemory, 0x4000, false, false, false, &mut fb_plain);
            reattached.tick(
                &AddressedMemory,
                0x4000,
                false,
                false,
                false,
                &mut fb_reattached,
            );
            assert_eq!(plain.debug_raster(), reattached.debug_raster());
            assert_eq!(plain.interrupt_active(), reattached.interrupt_active());
            assert_eq!(plain.cpu_clock_active(), reattached.cpu_clock_active());
        }
        assert_eq!(
            plain.debug_raster().0,
            1,
            "the frame wrapped after line 311"
        );
        assert!(fb_plain == fb_reattached, "both drew the same border");
        assert!(
            fb_plain.contains(&3),
            "the border colour reached the framebuffer"
        );
    }
}
