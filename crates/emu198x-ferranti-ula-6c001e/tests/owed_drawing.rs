//! Leaving drawing owed must never show: the same pins give the same clock and
//! interrupt on every half-cycle, and the same picture and saved state once
//! settled, wherever the settling falls.

use emu198x_bus_sinclair_zx_spectrum::timing::{SCREEN_HEIGHT, SCREEN_WIDTH};
use emu198x_bus_sinclair_zx_spectrum::{MemoryBus, Ula};
use emu198x_ferranti_ula_6c001e::{FerrantiUla, UlaRevision};
use emu198x_sinclair_zx_spectrum_ula::{ULAPLUS_DATA_PORT, ULAPLUS_REGISTER_PORT, UlaPlus};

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
    fn read_screen(&self, addr: u16) -> u8 {
        self.read(addr)
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) % n
    }
}

#[test]
fn owed_drawing_never_shows() {
    let mut rng = Rng(0x198C_5EED);
    let mut ram = Ram((0..65536).map(|_| rng.below(256) as u8).collect());
    let (mut stepped, mut owing) = (
        FerrantiUla::new(UlaRevision::Ferranti6C),
        FerrantiUla::new(UlaRevision::Ferranti6C),
    );
    let size = SCREEN_WIDTH * SCREEN_HEIGHT;
    let (mut a, mut b) = (vec![0; size], vec![0; size]);
    for ula in [&mut stepped, &mut owing] {
        ula.set_ulaplus(Some(UlaPlus::new(&a)));
    }
    let (mut addr, mut mreq, mut iorq, mut rfsh) = (0, false, false, false);
    for _ in 0..20_000 {
        for _ in 0..rng.below(60) {
            if rng.below(2) == 0 {
                addr = rng.below(65536) as u16;
                mreq = rng.below(2) == 0;
                iorq = !mreq && rng.below(4) == 0;
                rfsh = rng.below(8) == 0;
            }
            stepped.tick(&ram, addr, mreq, iorq, rfsh, &mut a);
            owing.tick_owing(&ram, addr, mreq, iorq, rfsh, &mut b);
            assert_eq!(stepped.cpu_clock_active(), owing.cpu_clock_active());
            assert_eq!(stepped.interrupt_active(), owing.interrupt_active());
        }
        owing.settle(&ram, &mut b);
        assert_eq!(stepped.floating_bus(), owing.floating_bus());
        assert!(
            postcard::to_allocvec(&stepped).expect("saves")
                == postcard::to_allocvec(&owing).expect("saves"),
            "saved states differ"
        );
        if rng.below(4) == 0 {
            let border = rng.below(256) as u8;
            stepped.write_fe(border);
            owing.write_fe(border);
        }
        if rng.below(4) == 0 {
            let port = [ULAPLUS_REGISTER_PORT, ULAPLUS_DATA_PORT][rng.below(2) as usize];
            let value = rng.below(256) as u8;
            for ula in [&mut stepped, &mut owing] {
                ula.ulaplus_mut().expect("fitted").write(port, value);
            }
        }
        ram.write(0x4000 + rng.below(0x1B00) as u16, rng.below(256) as u8);
    }
    assert!(a == b, "pictures differ");
    let (a, b) = (stepped.ulaplus(), owing.ulaplus());
    assert!(a == b && a.is_some(), "ULAplus pictures differ");
}

/// Over every stretch the chip calls free, no address holds the CPU up unless
/// it is contended and the stretch says so, and passing the stretch at once
/// leaves the same chip as ticking it.
#[test]
fn a_free_run_never_holds_the_cpu() {
    let mut rng = Rng(0xF1EE_5EED);
    let ram = Ram((0..65536).map(|_| rng.below(256) as u8).collect());
    let (mut stepped, mut passed) = (
        FerrantiUla::new(UlaRevision::Ferranti6C),
        FerrantiUla::new(UlaRevision::Ferranti6C),
    );
    let size = SCREEN_WIDTH * SCREEN_HEIGHT;
    let (mut a, mut b) = (vec![0; size], vec![0; size]);
    let (mut contended, mut held, mut snowed) = (0, 0, 0);
    for turn in 0..30_000 {
        if rng.below(4) == 0 {
            // A refresh of the screen's memory, which makes snow on some chips.
            let addr = 0x4000 + rng.below(0x1800) as u16;
            let ticks = 1 + rng.below(4) as usize;
            for &mreq in &[true, true, true, false][..ticks] {
                stepped.tick(&ram, addr, mreq, false, true, &mut a);
                passed.tick(&ram, addr, mreq, false, true, &mut b);
            }
        }
        let free = passed.free_run();
        snowed += u32::from(free.half_cycles == 0);
        let run = rng.below(u64::from(free.half_cycles) + 1) as u32;
        contended += u32::from(free.contended && run > 0);
        let addr = match rng.below(2) {
            0 if !free.contended => 0x5000 + rng.below(0x100) as u16,
            _ => 0x8000 + rng.below(0x100) as u16,
        };
        let interrupt = stepped.interrupt_active();
        let mut mreq = false;
        for _ in 0..run {
            mreq = rng.below(2) == 0;
            stepped.tick(&ram, addr, mreq, false, false, &mut a);
            assert!(
                stepped.cpu_clock_active(),
                "turn {turn}: held in a free run"
            );
            assert_eq!(stepped.interrupt_active(), interrupt);
        }
        passed.pass_unheld(run, mreq, false);
        assert_eq!(stepped.cpu_clock_active(), passed.cpu_clock_active());
        // Now a contended access, which looks back at the last strobe.
        for step in 0..6 {
            let mreq = step > 2;
            stepped.tick(&ram, 0x5001, mreq, false, false, &mut a);
            passed.tick(&ram, 0x5001, mreq, false, false, &mut b);
            assert_eq!(stepped.cpu_clock_active(), passed.cpu_clock_active());
            held += u32::from(!stepped.cpu_clock_active());
        }
        if rng.below(2) == 0 {
            continue;
        }
        // A whole access later, the latches for diagnosis agree as well.
        for (addr, mreq) in [
            (0x9000, false),
            (0x9000, true),
            (0x9000, true),
            (0x9001, false),
            (0x9002, false),
            (0x9002, false),
        ] {
            stepped.tick(&ram, addr, mreq, false, false, &mut a);
            passed.tick(&ram, addr, mreq, false, false, &mut b);
        }
        assert!(
            postcard::to_allocvec(&stepped).expect("saves")
                == postcard::to_allocvec(&passed).expect("saves"),
            "turn {turn}: saved states differ"
        );
    }
    assert!(a == b, "pictures differ");
    assert!(contended > 1_000 && held > 1_000, "{contended} {held}");
    assert!(snowed > 1_000, "{snowed}");
}
