# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.6](https://github.com/emu198x/ferranti-ula-6c001e/compare/emu198x-ferranti-ula-6c001e-v0.3.5...emu198x-ferranti-ula-6c001e-v0.3.6) - 2027-01-02

### Added

- host a ULAplus, and hold the CPU for its ports

## [0.3.5](https://github.com/emu198x/ferranti-ula-6c001e/compare/emu198x-ferranti-ula-6c001e-v0.3.4...emu198x-ferranti-ula-6c001e-v0.3.5) - 2026-12-30

### Added

- say how long the 48K's ULA leaves the CPU alone

## [0.3.4](https://github.com/emu198x/ferranti-ula-6c001e/compare/emu198x-ferranti-ula-6c001e-v0.3.3...emu198x-ferranti-ula-6c001e-v0.3.4) - 2026-12-29

### Performance

- let a machine leave drawing until something could notice it

## [0.3.3](https://github.com/emu198x/ferranti-ula-6c001e/compare/emu198x-ferranti-ula-6c001e-v0.3.2...emu198x-ferranti-ula-6c001e-v0.3.3) - 2026-12-24

### Added

- offer the crate under MIT or Apache-2.0

## [0.3.2](https://github.com/emu198x/ferranti-ula-6c001e/compare/emu198x-ferranti-ula-6c001e-v0.3.1...emu198x-ferranti-ula-6c001e-v0.3.2) - 2026-12-24

### Fixed

- hold the CPU clock by the ULA's own circuit

## [0.3.1](https://github.com/emu198x/ferranti-ula-6c001e/compare/emu198x-ferranti-ula-6c001e-v0.3.0...emu198x-ferranti-ula-6c001e-v0.3.1) - 2026-12-24

### Fixed

- trace the contention reference model from Chris Smith's book

## 0.3.0

### Fixed

- Snow, through the shared ULA engine 0.3.0: a snowed fetch keeps its column and takes the refresh's row, and only the fetch pair a refresh lands on is hit, so snow falls in odd columns and duplicates into even ones as on a real machine. The engine's serialized state gains three fields; callers must version their enclosing saves and reject 0.2 payloads before decoding.

## 0.2.0

### Fixed

- Preserve pending video fetches, the border output latch and pipeline phase
  through the shared ULA engine 0.2.0. The positional serialized layout changes;
  callers must version their enclosing saves and reject older payloads before
  decoding. Hardware stepping and rendering algorithms are unchanged.

## 0.1.0

### Added

- Implements the `Ula` trait from `emu198x-bus-sinclair-zx-spectrum` over the
  engine in `emu198x-sinclair-zx-spectrum-ula`, where both moved from the
  family's glue crate; the crate no longer depends on `common-sinclair-zx-spectrum`.
- First release under the `emu198x-ferranti-ula-6c001e` name. Until now the crate was
  `ferranti-ula-6c001e`, versioned with the Emu198x suite and unpublished; the entries below are from that name.

## [0.2.0](https://github.com/emu198x/emu198x/releases/tag/ferranti-ula-6c001e-v0.2.0) - 2026-06-04

### Other

- *(release)* independent per-machine versioning, baseline 0.2.0
- Open Emu198x for public release
- Rename BoardIssue → UlaRevision with explicit revision variants
- Reattach Spectrum ULA timing config on snapshot restore
- Add Spectrum snapshots and headless runner
- Add Ferranti ULA and 48K frame loop
