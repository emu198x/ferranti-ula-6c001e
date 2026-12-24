# ferranti-ula-6c001e

The Ferranti 6C001E, the ULA of the ZX Spectrum 16K and 48K, as a Rust crate
you can use on its own.

| Crate | Registry |
|---|---|
| [`emu198x-ferranti-ula-6c001e`](https://github.com/emu198x/ferranti-ula-6c001e/tree/main/crates/emu198x-ferranti-ula-6c001e) | [crates.io](https://crates.io/crates/emu198x-ferranti-ula-6c001e) |

Part of [Emu198x](https://emu198x.github.io/), a family of cycle-accurate
retro-computing emulators. The 16K, 48K and Spectrum+ use it.

## What it models

The crate implements the `Ula` trait from
[`emu198x-bus-sinclair-zx-spectrum`](https://crates.io/crates/emu198x-bus-sinclair-zx-spectrum)
over the shared video engine in
[`emu198x-sinclair-zx-spectrum-ula`](https://crates.io/crates/emu198x-sinclair-zx-spectrum-ula).
It adds the variant's own contention and port decoding.

- **Contention:** the gate that withholds the CPU clock. The crate also holds a
  runnable model of the circuit as Chris Smith's book draws it, which the tests
  use as a reference. It is hidden from the public API.
- **Frame:** the 48K's frame and interrupt timing.
- **Port `$FE`:** the border, the speaker bit, the keyboard rows and the EAR
  feedback bit.
- **Video:** the screen fetch, the floating bus and snow. The Ferranti ULA
  ignores `/RFSH`, so a refresh in screen RAM can collide with a video fetch.
- **Recorder:** an optional half-cycle recorder that shows what the ULA was
  given and what it decided.

The machine ticks the ULA every half-cycle before the CPU and reads its pins
between ticks. There are no bus callbacks, as with every Emu198x chip. The ULA
renders palette indices; RGBA conversion is a separate stage.

`UlaRevision` selects one of two families, which differ in how port `$FE`
reflects the EAR bit:

- `Ferranti5C`: the 5C102E (Issue 1) and 5C112E (Issue 2). EAR feedback is
  `MIC | EAR`.
- `Ferranti6C`: the 6C001E (Issue 3 and later). EAR feedback is the EAR bit
  alone.

The source cites Smith's chapter 24 for six revisions (5C102E, 5C112E,
6C001E-6, 6C001E-7, 6C011E and 7K010E-5), and says this EAR bit is the only
software-visible difference. It says the subvariants inside each family differ
only in DRAM-margin handling, which the crate does not model. I have not
checked those statements, and the source does not say which setting the 6C011E
takes. The 7K010E has its own crate.

## Using it

```rust
use emu198x_bus_sinclair_zx_spectrum::timing::{SCREEN_HEIGHT, SCREEN_WIDTH};
use emu198x_bus_sinclair_zx_spectrum::{MemoryBus, Ula};
use emu198x_ferranti_ula_6c001e::{FerrantiUla, UlaRevision};

// The machine supplies the memory the ULA reads the screen from.
struct Ram(Vec<u8>);

impl MemoryBus for Ram {
    fn read(&self, addr: u16) -> u8 {
        self.0[usize::from(addr)]
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.0[usize::from(addr)] = value;
    }
    fn is_contended(&self, addr: u16) -> bool {
        (0x4000..0x8000).contains(&addr)
    }
}

let memory = Ram(vec![0; 0x10000]);
let mut ula = FerrantiUla::new(UlaRevision::Ferranti6C);
let mut frame = vec![0u8; SCREEN_WIDTH * SCREEN_HEIGHT];

// One half-cycle: the CPU's address, MREQ, IORQ and RFSH pins as it left them.
ula.tick(&memory, 0x4000, false, false, false, &mut frame);
let cpu_runs = ula.cpu_clock_active();
```

The [API documentation](https://docs.rs/emu198x-ferranti-ula-6c001e) is on
docs.rs.

**Restoring saved state.** After restoring a `FerrantiUla`, call
`reattach_config` to reinstall the engine's timing.

Version 0.3 adopts shared ULA engine 0.3, whose serialized state adds the snow
fields (`snow_mode`, `snow_row`, `snow_was_armed`), so its positional layout
differs from 0.2. Version 0.2 preserved the video engine's pending fetches,
border output latch, VidEN and falling-edge phase and address, and its layout
differs from 0.1. Callers must version their enclosing save format and reject
older payloads before decoding, because the missing pipeline state cannot be
recovered exactly.

## How it is checked

Each row is a group of tests in
[`tests/`](https://github.com/emu198x/ferranti-ula-6c001e/tree/main/crates/emu198x-ferranti-ula-6c001e/tests)
or in the crate's source. FUSE is an emulator, not a measurement of
hardware. *Smith* is Chris Smith's *The ZX Spectrum ULA*.

| Area | Checked against |
|---|---|
| The gate model | Traced from Figure 18-15 of Smith (p206). It reproduces the waits in his Figure 18-3 and text, and FUSE's four port classes (`C:1 C:3`, `C:1 C:1 C:1 C:1`, `N:1 C:3`, `N:4`) at every arrival phase under one rotation |
| The gate model on multi-cycle instructions | FUSE, at the same rotation as the port classes |
| Where the contention window opens | The `zx_ula` project's line and interrupt counts against FUSE, both anchored to the interrupt with no fitted offset. The test pins the three T-state displacement between them |
| The delay table | Smith's wait rule (p192): the clock waits while C2 or C3 is high. Both CPU edge parities |
| Port contention classes | FUSE's port classes as the code documents them: an even port is contended whatever its page, an odd port only on a contended page |
| The same circuit in Verilog | Two testbenches run the opencores.org `zx_ula` project's design under Icarus Verilog. They are run by hand, and need your own copy of that project |
| EAR feedback, port `$FE` reads, frame timing, interrupt pulse, snow, floating bus | Expected values in the tests. The tests name no outside source |

No test here compares the crate with a recording from a real Spectrum. I found
none.

## Known accuracy bugs

Every Emu198x chip shares one issue tracker, in the
[emulator's repository](https://github.com/emu198x/emu198x/issues?q=is%3Aissue%20is%3Aopen%20label%3Achip%3Aferranti-ula-6c001e),
where this chip's issues carry the `chip:ferranti-ula-6c001e` label. This list
was last checked against it on 10 December 2026.

- **A committed access does not suppress contention.** The shared engine has no
  `MREQT23` term, so a memory access that has already committed does not
  suppress contention that would otherwise fire. This crate carries an ignored
  test for it, `a_committed_access_suppresses_contention_that_would_otherwise_fire`.
  About 40 lines of this repository's test code are uncovered until it runs.
  ([emu198x#2658](https://github.com/emu198x/emu198x/issues/2658))

## Uncertainties

These are places where I don't know that the crate is right.

- **The contention window opens three T-states later than FUSE's.** The HDL
  and FUSE describe the same window, with the same shape and duty, displaced by
  exactly three T-states. The Verilog bench measures the first stall at T-state
  14338 after the interrupt, and FUSE contends from 14335. The testbench notes
  call this a central open question, and the test locks the measured value.
- **The engine has not been scored against the gate model, pin for pin.** The two
  tests that score the engine's gate against the model are ignored
  diagnostics. One is marked unsound as written, because it feeds the gate the
  current pin state, half a cycle off from how the driver ticks. Its header
  says the engine is known to disagree with the model.
- **The port-contention paths are redundant in the model.** The memory
  gate's `/IORQ` input and the I/O gate reach the same answer for the four port classes, and the
  tests cannot tell them apart. Telling them apart needs a fifth class, and
  none of the obvious ones does it.
- **Port contention costs.** The Verilog bench confirms the I/O contention path
  exists and applies to even ports only. It does not establish the cost for
  each class. That needs a testbench driving realistic Z80 M-cycles.

## Not modelled

- **DRAM-margin differences between revisions.** The source says the
  subvariants inside each family differ only in this. The crate has no setting
  for it.

## Reporting a difference from real hardware

Open an issue on
[emu198x/emu198x](https://github.com/emu198x/emu198x/issues/new/choose),
whether you use this crate on its own or inside the emulator. This
repository takes pull requests but not issues, so that every report is in
one place and nobody has to know which chip is at fault before filing.

The most useful reports name the Spectrum model and board issue, include the
program or sequence of port accesses, and say what real hardware does and how
you know: a manual page, a recording, or a test from a published suite.

## Contributing

See the [contributing guide](https://github.com/emu198x/.github/blob/main/CONTRIBUTING.md).
A fix should cite the hardware source it follows and come with a test that
fails without it.

## Releases and licence

The crate is versioned on its own and bumps only when it changes; see the
[changelog](https://github.com/emu198x/ferranti-ula-6c001e/blob/main/crates/emu198x-ferranti-ula-6c001e/CHANGELOG.md).
Releases go through release-plz: merging its release pull request tags the
crate and publishes it.

Licensed GPL-2.0-or-later.
