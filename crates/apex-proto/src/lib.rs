//! Protokol katmanı (G/Ç yok): paket, sağlama, komut sabitleri, güvenlik süzgeci.

pub mod checksum;
pub mod cmd;
pub mod decode;
pub mod encode;
pub mod keys;
pub mod packet;
pub mod safety;
pub mod screen;

pub use checksum::{apply_checksum, ChecksumAlgo, ChecksumPos};
pub use decode::{
    decode_dongle_status, decode_dpi, decode_input_report, decode_options0, decode_relay_status,
    is_invalid_response, relay_ready, DecodeError, DongleStatus, DpiStages, InputEvent,
    MouseOptions, RelayStatus, SleepTimes,
};
pub use encode::{
    rate_code, set_options0, set_options1, set_profile, EncodeError, Options0Change, Options1Change,
};
pub use packet::Packet;
pub use safety::{
    check, check_erase, check_packet, SafetyError, SafetyMode, BLOCKED, DONGLE_RANGE_ALLOWED,
    WRITE_ALLOWED,
};
