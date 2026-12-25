//! The setup data of the codecs themselves. H.264 and MPEG-2 keep the picture
//! size there, and the first three say how deep the colour is.

/// What such data can say. Anything it does not stays empty.
#[derive(Debug, Default, PartialEq)]
pub struct Setup {
    pub profile: Option<String>,
    pub size: Option<(u32, u32)>,
    pub rate: Option<f64>,
    /// Every frame is whole. Without it a file may still hold whole frames.
    pub progressive: bool,
    pub bits: Option<u8>,
    pub chroma: Option<&'static str>,
    pub primaries: u16,
    pub transfer: u16,
}

fn chroma(code: u32) -> Option<&'static str> {
    ["4:0:0", "4:2:0", "4:2:2", "4:4:4"].get(code as usize).copied()
}

/// Reads a few bits at a time.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// Up to 32 bits.
    fn take(&mut self, count: usize) -> Option<u32> {
        let mut value = 0u64;
        for _ in 0..count {
            let byte = *self.bytes.get(self.at / 8)?;
            value = value << 1 | u64::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value as u32)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.take(1)? == 1)
    }

    /// Exp-Golomb: as many zeros as there are bits after the first one.
    fn golomb(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1) as u32 + self.take(zeros)?)
    }

    /// The same for numbers that may be negative.
    fn signed(&mut self) -> Option<i32> {
        let n = i64::from(self.golomb()?);
        Some(if n % 2 == 1 { (n + 1) / 2 } else { -(n / 2) } as i32)
    }
}

/// The `avcC` record, which holds a sequence parameter set.
pub fn avc_record(record: &[u8]) -> Option<Setup> {
    let length = u16::from_be_bytes([*record.get(6)?, *record.get(7)?]) as usize;
    let rest = record.get(8..)?;
    sequence(&rest[..length.min(rest.len())])
}

/// H.264's sequence parameter set (ITU-T H.264, 7.3.2.1.1), from its first byte.
pub fn sequence(unit: &[u8]) -> Option<Setup> {
    // A 3 is put after two zeros, so that no start code turns up inside.
    let mut plain = Vec::with_capacity(unit.len().min(1024));
    for (at, &byte) in unit.iter().take(1024).enumerate() {
        if !(byte == 3 && at >= 2 && unit[at - 2..at] == [0, 0]) {
            plain.push(byte);
        }
    }
    let mut b = Bits { bytes: &plain, at: 0 };
    if b.take(8)? & 0x1F != 7 {
        return None;
    }
    let (profile, limits, level) = (b.take(8)?, b.take(8)?, b.take(8)?);
    b.golomb()?;
    let mut setup = Setup { bits: Some(8), chroma: chroma(1), ..Default::default() };
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let format = b.golomb()?;
        if format == 3 {
            b.flag()?;
        }
        setup.chroma = chroma(format);
        setup.bits = Some(8 + b.golomb()?.min(24) as u8);
        b.golomb()?;
        b.flag()?;
        if b.flag()? {
            for list in 0..if format == 3 { 12 } else { 8 } {
                if b.flag()? {
                    skip_scaling(&mut b, if list < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    let name = match profile {
        66 => "Baseline",
        77 => "Main",
        88 => "Extended",
        100 => "High",
        110 => "High 10",
        122 => "High 4:2:2",
        244 => "High 4:4:4",
        44 => "CAVLC 4:4:4",
        _ => "",
    };
    if !name.is_empty() {
        // The fourth limit means every frame stands on its own.
        let intra = if profile >= 110 && limits & 0x10 != 0 { " Intra" } else { "" };
        setup.profile = Some(format!("{name}{intra}, level {}.{}", level / 10, level % 10));
    }
    b.golomb()?;
    match b.golomb()? {
        0 => {
            b.golomb()?;
        }
        1 => {
            b.flag()?;
            b.signed()?;
            b.signed()?;
            for _ in 0..b.golomb()?.min(255) {
                b.signed()?;
            }
        }
        _ => {}
    }
    b.golomb()?;
    b.flag()?;
    let across = u64::from(b.golomb()?) + 1;
    let down = u64::from(b.golomb()?) + 1;
    setup.progressive = b.flag()?;
    let fields = if setup.progressive { 1 } else { 2 };
    if !setup.progressive {
        b.flag()?;
    }
    b.flag()?;
    let mut cut = [0u64; 4];
    if b.flag()? {
        for side in &mut cut {
            *side = b.golomb()?.into();
        }
    }
    let (step_x, step_y) = match setup.chroma {
        Some("4:2:0") => (2, 2),
        Some("4:2:2") => (2, 1),
        _ => (1, 1),
    };
    let width = (across * 16).checked_sub((cut[0] + cut[1]) * step_x)?;
    let height = (down * 16 * fields).checked_sub((cut[2] + cut[3]) * step_y * fields)?;
    setup.size = Some((width.try_into().ok()?, height.try_into().ok()?));
    // What follows is optional, and the size counts without it.
    let _ = extras(&mut b, &mut setup);
    Some(setup)
}

fn skip_scaling(b: &mut Bits, count: usize) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..count {
        if next != 0 {
            next = (last + i64::from(b.signed()?)).rem_euclid(256);
        }
        last = if next == 0 { last } else { next };
    }
    Some(())
}

/// Colour and frame rate, from the "video usability information".
fn extras(b: &mut Bits, setup: &mut Setup) -> Option<()> {
    if !b.flag()? {
        return None;
    }
    if b.flag()? && b.take(8)? == 255 {
        b.take(32)?;
    }
    if b.flag()? {
        b.flag()?;
    }
    if b.flag()? {
        b.take(4)?;
        if b.flag()? {
            setup.primaries = b.take(8)? as u16;
            setup.transfer = b.take(8)? as u16;
            b.take(8)?;
        }
    }
    if b.flag()? {
        b.golomb()?;
        b.golomb()?;
    }
    if b.flag()? {
        let (tick, scale) = (b.take(32)?, b.take(32)?);
        // Counted in fields, two to a frame.
        if tick > 0 && scale > 0 {
            setup.rate = Some(f64::from(scale) / (2.0 * f64::from(tick)));
        }
    }
    Some(())
}

/// The `hvcC` record. The size is only in the parameter sets, but every
/// container that holds this record says the size itself.
pub fn hevc_record(record: &[u8]) -> Option<Setup> {
    let record = record.get(..19)?;
    let level = u32::from(record[12]);
    let name = match record[1] & 0x1F {
        1 => "Main",
        2 => "Main 10",
        3 => "Main Still Picture",
        4 => "Range Extensions",
        _ => "",
    };
    let level = format!("level {}.{}", level / 30, level % 30 / 3);
    Some(Setup {
        profile: (!name.is_empty()).then(|| format!("{name}, {level}")),
        bits: Some(8 + (record[17] & 7)),
        chroma: chroma(u32::from(record[16] & 3)),
        ..Default::default()
    })
}

/// The `av1C` record.
pub fn av1_record(record: &[u8]) -> Option<Setup> {
    let record = record.get(..4)?;
    let flag = |bit: u8| record[2] >> bit & 1 == 1;
    let name = ["Main", "High", "Professional"].get(usize::from(record[1] >> 5));
    Some(Setup {
        profile: name.map(|n| n.to_string()),
        bits: Some(match (flag(6), flag(5)) {
            (true, true) => 12,
            (true, false) => 10,
            _ => 8,
        }),
        chroma: chroma(match (flag(4), flag(3), flag(2)) {
            (true, ..) => 0,
            (_, true, true) => 1,
            (_, true, false) => 2,
            _ => 3,
        }),
        ..Default::default()
    })
}

/// MPEG-1 and MPEG-2, from the sequence header's start code.
pub fn mpeg_sequence(bytes: &[u8]) -> Option<Setup> {
    let mut b = Bits { bytes: bytes.get(4..)?, at: 0 };
    let (mut width, mut height) = (b.take(12)?, b.take(12)?);
    b.take(4)?;
    let rate = match b.take(4)? {
        1 => Some(24000.0 / 1001.0),
        2 => Some(24.0),
        3 => Some(25.0),
        4 => Some(30000.0 / 1001.0),
        5 => Some(30.0),
        6 => Some(50.0),
        7 => Some(60000.0 / 1001.0),
        8 => Some(60.0),
        _ => None,
    };
    let mut setup = Setup { rate, bits: Some(8), chroma: chroma(1), ..Default::default() };
    // MPEG-2 follows with an extension, which holds the upper bits of the size.
    let more = super::find(bytes, &[0, 0, 1, 0xB5]).and_then(|at| bytes.get(at + 4..));
    if let Some(more) = more {
        let mut b = Bits { bytes: more, at: 0 };
        // Other extensions start the same way, with another number.
        if b.take(4)? == 1 {
            let kind = b.take(8)?;
            setup.profile = mpeg2_profile(kind);
            setup.progressive = b.flag()?;
            setup.chroma = chroma(b.take(2)?);
            width |= b.take(2)? << 12;
            height |= b.take(2)? << 12;
        }
    }
    setup.size = Some((width, height));
    Some(setup)
}

fn mpeg2_profile(kind: u32) -> Option<String> {
    // The 4:2:2 profile came later and has numbers of its own.
    if matches!(kind, 0x82 | 0x85) {
        return Some("4:2:2".into());
    }
    let profile = match kind >> 4 {
        1 => "High",
        4 => "Main",
        5 => "Simple",
        _ => return None,
    };
    let level = match kind & 0xF {
        4 => " at High level",
        6 => " at High 1440 level",
        8 => " at Main level",
        10 => " at Low level",
        _ => "",
    };
    Some(format!("{profile}{level}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_golomb_numbers() {
        // 1, 010, 011, 00100, 00101
        let mut b = Bits { bytes: &[0b1010_0110, 0b0100_0010, 0b1000_0000], at: 0 };
        for expected in 0..5 {
            assert_eq!(b.golomb(), Some(expected));
        }
        let mut b = Bits { bytes: &[0b0100_1100, 0b1000_0101, 0], at: 0 };
        assert_eq!([b.signed(), b.signed(), b.signed(), b.signed()], [1, -1, 2, -2].map(Some));
        assert_eq!(Bits { bytes: &[0; 9], at: 0 }.golomb(), None);
        assert_eq!(Bits { bytes: &[], at: 0 }.golomb(), None);
    }
}
