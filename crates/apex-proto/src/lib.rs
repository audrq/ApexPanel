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
    enabled_stage_count, first_enabled_stage, is_invalid_response, is_valid_dpi_value,
    is_valid_slot_dpi, relay_ready, round_dpi, sanitize_slot_dpi, DecodeError, DongleStatus,
    DpiStages, InputEvent, MouseOptions, RelayStatus, SleepTimes, DEFAULT_STAGE_COLORS, DPI_MAX,
    DPI_MIN, DPI_STEP, MAX_DPI_STAGES,
};
pub use encode::{
    rate_code, set_options0, set_options1, set_profile, EncodeError, Options0Change, Options1Change,
};
pub use packet::Packet;
pub use safety::{
    check, check_erase, check_packet, SafetyError, SafetyMode, BLOCKED, DONGLE_RANGE_ALLOWED,
    WRITE_ALLOWED,
};
