//! Protokol katmanı (G/Ç yok): paket, sağlama, komut sabitleri, güvenlik süzgeci.

pub mod checksum;
pub mod cmd;
pub mod decode;
pub mod packet;
pub mod safety;

pub use checksum::{apply_checksum, ChecksumAlgo, ChecksumPos};
pub use decode::{
    decode_dongle_status, decode_input_report, is_invalid_response, DecodeError, DongleStatus,
    InputEvent,
};
pub use packet::Packet;
pub use safety::{check, SafetyError, SafetyMode, BLOCKED};
