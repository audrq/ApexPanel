use crate::packet::Packet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumPos {
    Bit7,
    Bit8,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumAlgo {
    InvertedSum,
    Sum,
}

/// `Bit7`: p[7], p[0..7] üzerinden; `Bit8`: p[8], p[0..8] üzerinden.
pub fn apply_checksum(p: &mut Packet, pos: ChecksumPos, algo: ChecksumAlgo) {
    let idx = match pos {
        ChecksumPos::Bit7 => 7,
        ChecksumPos::Bit8 => 8,
        ChecksumPos::None => return,
    };
    let sum = p.0[..idx].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    p.0[idx] = match algo {
        ChecksumAlgo::InvertedSum => 0xFF - sum,
        ChecksumAlgo::Sum => sum,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_bit7_inverted() {
        let mut p = Packet::new(0x8F);
        apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
        assert_eq!(p.0[7], 0x70);
    }

    #[test]
    fn checksum_bit8_sum() {
        let mut p = Packet::new(0x83);
        p.0[1] = 0x01;
        apply_checksum(&mut p, ChecksumPos::Bit8, ChecksumAlgo::Sum);
        assert_eq!(p.0[8], 0x84);
    }

    #[test]
    fn checksum_wraps() {
        let mut p = Packet::new(0xFF);
        p.0[1] = 0xFF;
        apply_checksum(&mut p, ChecksumPos::Bit7, ChecksumAlgo::InvertedSum);
        assert_eq!(p.0[7], 0x01);
    }

    #[test]
    fn checksum_bit8_inverted() {
        let mut p = Packet::new(0x83);
        p.0[1] = 0x01;
        apply_checksum(&mut p, ChecksumPos::Bit8, ChecksumAlgo::InvertedSum);
        assert_eq!(p.0[8], 0x7B);
    }

    #[test]
    fn checksum_none_leaves_packet() {
        let mut p = Packet::new(0x83);
        let before = p;
        apply_checksum(&mut p, ChecksumPos::None, ChecksumAlgo::Sum);
        assert_eq!(p, before);
    }
}
