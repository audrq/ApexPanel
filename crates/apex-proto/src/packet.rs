/// 64 baytlık cihaz paketi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet(pub [u8; 64]);

impl Packet {
    pub fn new(cmd: u8) -> Packet {
        let mut b = [0u8; 64];
        b[0] = cmd;
        Packet(b)
    }

    pub fn cmd(&self) -> u8 {
        self.0[0]
    }

    /// HID raporu: başa report id 0 eklenir (65 bayt).
    pub fn to_report(&self) -> [u8; 65] {
        let mut r = [0u8; 65];
        r[1..].copy_from_slice(&self.0);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_has_zero_id() {
        let r = Packet::new(0x80).to_report();
        assert_eq!(r.len(), 65);
        assert_eq!(r[0], 0);
        assert_eq!(r[1], 0x80);
    }

    #[test]
    fn cmd_roundtrip() {
        assert_eq!(Packet::new(0x8F).cmd(), 0x8F);
    }
}
